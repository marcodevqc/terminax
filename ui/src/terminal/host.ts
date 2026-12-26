// One TermHost per Pane: the xterm instance, its addons and its Session. It lives outside React,
// so a Pane that moves in the split tree keeps its terminal and scrollback.

import { PaneRules, type PaneSet } from "@/highlights/pane";
import type { Trigger } from "@/highlights/model";
import { Terminal, type IDisposable, type IMarker, type ITheme } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebglAddon } from "@xterm/addon-webgl";
import { UnicodeGraphemesAddon } from "@xterm/addon-unicode-graphemes";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { SearchAddon } from "@xterm/addon-search";
import { ImageAddon } from "@xterm/addon-image";
import { LigaturesAddon } from "@xterm/addon-ligatures";
import { openUrl } from "@tauri-apps/plugin-opener";
import type { Profile, SerialSpec } from "@/profiles/model";
import { deviceGone, SERIAL_WAIT_MS } from "./serial-wait";
import { failureState, inTauri, serialBreak, serialLineEnding, serialOpen, telnetOpen, sessionAck, sessionClose, sessionOpen, sessionResize, sessionWrite, sshOpen, sshPromptAnswer, type ForwardStatus, type Login, type OpenOpts, type SessionEvent, type SshPrompt, type SshState, type TorProgress } from "@/lib/ipc";
import { readClipboard, writeClipboard } from "@/lib/clipboard";
import type { Config, Theme } from "@/theme/types";
import { isSafeLink, parseOsc133, parseOsc7 } from "./shell-integration";
import { pasteLines, pastePayload, sanitizePaste } from "./paste";
import { FOLLOW_LINES } from "@/files/model";
import { isMouseReport } from "@/workspace/broadcast";
import { plainText, type Recorder } from "@/snippets/macro";

export type PaneInfo = {
  cwd: string | null;
  title: string | null;
  renderer: "webgl" | "dom";
  cols: number;
  rows: number;
  exited: boolean;
  exitCode: number | null;
  latencyMs: number | null;
  /** Set while an SSH Pane is not (yet) connected; null once it is. */
  ssh: SshState | null;
  /** The login method that connected this SSH Pane. */
  login: Login | null;
  /** The backend Session while it runs; the File Panel opens SFTP on it. */
  session: number | null;
  /** The SSH Session's first prompt is up (see `firstPrompt`). */
  settled?: boolean;
  /** Tor's start-up while this Pane connects through it. */
  tor?: TorProgress | null;
  /** The Session's port forwards by id, as last reported. */
  forwards?: Record<number, ForwardStatus>;
  /** X11 connections open, once the server agreed to forward X11; null when not forwarding. */
  x11?: number | null;
};

export type HostEvents = {
  info: (info: Partial<PaneInfo>) => void;
  activity: () => void;
  bell: () => void;
  pasteRequest: (req: PasteRequest) => void; // multi-line paste waiting for confirmation
  /** Whether this Pane is the one the user is working in; focus is never taken otherwise. */
  isActive: () => boolean;
  /** An SSH Session just logged in. */
  connected: () => void;
  /** The other Panes typed input also goes to (Broadcast Input). */
  fanout: () => TermHost[];
  forward: (f: ForwardStatus) => void;
  /** The highlight rules and triggers this Pane uses now (M6-04). */
  rules: () => PaneSet;
  trigger: (t: Trigger, line: string) => void;
};

export const FONT_STACKS: Record<string, string> = {
  "JetBrains Mono": '"JetBrains Mono Variable", "Symbols Nerd Font Mono", monospace',
  "Geist Mono": '"Geist Mono Variable", "Symbols Nerd Font Mono", monospace',
};
export const fontStack = (family: string) => FONT_STACKS[family] ?? `"${family.replace(/["\\]/g, "")}", "Symbols Nerd Font Mono", monospace`;

export function xtermTheme(t: Theme, rule: string): ITheme {
  const [black, red, green, yellow, blue, magenta, cyan, white, brightBlack, brightRed, brightGreen, brightYellow, brightBlue, brightMagenta, brightCyan, brightWhite] = t.ansi;
  return {
    background: t.background,
    foreground: t.foreground,
    cursor: t.cursor,
    cursorAccent: t.background,
    selectionBackground: t.selection,
    selectionInactiveBackground: t.selection + "99",
    scrollbarSliderBackground: rule + "aa",
    scrollbarSliderHoverBackground: rule,
    scrollbarSliderActiveBackground: rule,
    overviewRulerBorder: "#00000000",
    black, red, green, yellow, blue, magenta, cyan, white,
    brightBlack, brightRed, brightGreen, brightYellow, brightBlue, brightMagenta, brightCyan, brightWhite,
  };
}

const ACK_BATCH = 64 * 1024;
const enc = new TextEncoder();
const keys = new TextDecoder();

/** `auto`: typed by a trigger, not the user: it never takes focus from where they are working. */
export type PasteOpts = { enter?: boolean; solo?: boolean; auto?: boolean };
/** A multi-line paste waiting for the paste guard, with the options it was made with. */
export type PasteRequest = { text: string } & PasteOpts;

export class TermHost {
  readonly term: Terminal;
  readonly el: HTMLDivElement;
  readonly search = new SearchAddon();
  private fit = new FitAddon();
  private webgl: WebglAddon | null = null;
  private ligatures: LigaturesAddon | null = null;
  private opened = false;
  private sessionId: number | null = null;
  /** The open Session's id, for commands about it (a session log). */
  get session(): number | null {
    return this.sessionId;
  }

  /** What Enter sends on this serial line, once changed from the Profile's (M7-02). */
  enter: SerialSpec["enter"] | null = null;
  setEnter(enter: SerialSpec["enter"]) {
    this.enter = enter;
    if (this.sessionId !== null) void serialLineEnding(this.sessionId, enter);
  }
  sendBreak() {
    if (this.sessionId !== null) void serialBreak(this.sessionId).catch(() => {});
  }
  private pendingAck = 0;
  private ackTimer: number | null = null;
  private resizeFrame = 0;
  private lastSize = { cols: 0, rows: 0 };
  private disposables: IDisposable[] = [];
  private config: Config;
  private keyAt: number | null = null;
  /** Prompt marks (OSC 133;A), oldest first. */
  readonly prompts: IMarker[] = [];
  private outputStart: IMarker | null = null;
  private lastOutput: { start: IMarker; end: IMarker } | null = null;
  events: HostEvents;
  /** Set for a Pane opened from a Profile; otherwise the local shell runs. */
  profile: Profile | null = null;
  /** How this Pane was opened: through Tor once, as a Burner, or a quick connect. */
  opts: OpenOpts = {};
  /** Restored: a remote Pane that connects only when asked, a local shell's folder. */
  held = false;
  startIn: string | null = null;

  constructor(config: Config, theme: Theme, rule: string, events: HostEvents) {
    this.config = config;
    this.events = events;
    this.el = document.createElement("div");
    this.el.className = "term-host";
    const t = config.terminal;
    this.term = new Terminal({
      allowProposedApi: true,
      fontFamily: fontStack(t.font_family),
      fontSize: t.font_size,
      lineHeight: t.line_height,
      cursorStyle: t.cursor_style,
      cursorBlink: t.cursor_blink,
      cursorInactiveStyle: "outline",
      scrollback: t.scrollback,
      rightClickSelectsWord: t.right_click === "select-word",
      theme: xtermTheme(theme, rule),
      overviewRuler: { width: 8 },
      minimumContrastRatio: 1,
      rescaleOverlappingGlyphs: true,
      customGlyphs: true,
      drawBoldTextInBrightColors: false,
      smoothScrollDuration: 0,
      windowsPty: navigator.userAgent.includes("Windows") ? { backend: "conpty" } : undefined,
    });
    this.term.loadAddon(this.fit);
    this.term.loadAddon(this.search);
    // Emoji ZWJ sequences, flags and combining marks take their real width (sets "15-graphemes").
    this.term.loadAddon(new UnicodeGraphemesAddon());
    this.term.loadAddon(
      new WebLinksAddon((ev, uri) => {
        // Links open only on Ctrl/Cmd+click, and only http(s).
        if ((ev.ctrlKey || ev.metaKey) && isSafeLink(uri)) void (inTauri ? openUrl(uri) : window.open(uri, "_blank", "noopener"));
      }),
    );
    // Caps keep a hostile image stream from eating memory.
    this.term.loadAddon(new ImageAddon({ pixelLimit: 16_777_216, storageLimit: 64, sixelSizeLimit: 25_000_000 }));
    this.wire();
  }

  private wire() {
    const term = this.term;
    // shortcut: xterm's onUserInput is internal (6.0); if it moves, Broadcast Input sends nothing
    // further rather than risk replies, and this needs the new name.
    const core = (term as unknown as { _core?: { coreService?: { onUserInput?: (f: () => void) => IDisposable } } })._core;
    const userInput = core?.coreService?.onUserInput?.(() => (this.byUser = true));
    if (userInput) this.disposables.push(userInput);
    this.disposables.push(new PaneRules(term, () => this.events.rules(), (t, line) => this.events.trigger(t, line), () => term.options.theme?.background ?? "#000000"));
    this.disposables.push(
      term.onData((s) => {
        this.keyAt = performance.now();
        this.input(enc.encode(s));
      }),
      term.onBinary((s) => this.input(Uint8Array.from(s, (c) => c.charCodeAt(0) & 255))),
      term.onTitleChange((title) => this.events.info({ title })),
      term.onBell(() => this.events.bell()),
      term.onRender(() => {
        if (this.keyAt !== null) {
          this.events.info({ latencyMs: performance.now() - this.keyAt });
          this.keyAt = null;
        }
      }),
      term.onSelectionChange(() => {
        if (this.config.terminal.copy_on_select && term.hasSelection()) void writeClipboard(term.getSelection());
      }),
      term.parser.registerOscHandler(7, (data) => {
        const cwd = parseOsc7(data);
        if (cwd) this.events.info({ cwd });
        return true;
      }),
      term.parser.registerOscHandler(133, (data) => {
        const m = parseOsc133(data);
        if (!m) return false;
        if (m.kind === "prompt-start") {
          this.promptSeen?.();
          const marker = term.registerMarker(0);
          if (marker) {
            this.prompts.push(marker);
            marker.onDispose(() => this.prompts.splice(this.prompts.indexOf(marker), 1));
            term.registerDecoration({ marker, overviewRulerOptions: { color: getComputedStyle(document.documentElement).getPropertyValue("--color-accent").trim() || "#ffb547", position: "full" } });
          }
        } else if (m.kind === "command-executed") {
          this.outputStart = term.registerMarker(0) ?? null;
        } else if (m.kind === "command-finished" && this.outputStart) {
          const end = term.registerMarker(0);
          if (end) this.lastOutput = { start: this.outputStart, end };
          this.outputStart = null;
        }
        return true;
      }),
    );
    // Copy and Paste are rebindable shortcuts (workspace/shortcuts.ts), caught before xterm.
    // Intercept native paste (context menu, middle click on Linux) to guard multi-line text.
    this.el.addEventListener(
      "paste",
      (e) => {
        const text = e.clipboardData?.getData("text/plain") ?? "";
        e.preventDefault();
        e.stopPropagation();
        this.paste(text);
      },
      true,
    );
  }

  async pasteFromClipboard() {
    const text = await readClipboard();
    if (text) this.paste(text);
  }

  /** Paste sanitized text, asking first when it holds more than one line. The options travel
   * with this paste (through the guard's question too), never as state another paste could
   * pick up: `enter` presses Enter after it (a Snippet set to run), `solo` keeps it to this
   * Pane while Broadcast Input is on (compose). */
  paste(text: string, confirmed = false, opts: PasteOpts = {}) {
    const clean = sanitizePaste(text);
    if (!clean) return;
    if (pasteLines(clean).length > 1 && !confirmed) return this.events.pasteRequest({ text: clean, ...opts });
    // A paste is the user's even when a click (the context menu, middle button) started it.
    this.pasting = true;
    this.solo = !!opts.solo;
    try {
      this.term.paste(pastePayload(clean));
      // After the paste, not inside it: a bracketed paste never runs its own newline.
      if (opts.enter) this.term.input("\r");
    } finally {
      this.pasting = false;
      this.solo = false;
    }
    if (!opts.auto) this.term.focus();
  }



  copySelection() {
    if (this.term.hasSelection()) void writeClipboard(this.term.getSelection());
  }

  /** Copy the output of the last finished command (needs OSC 133 C and D). */
  copyLastOutput(): boolean {
    const o = this.lastOutput;
    if (!o || o.start.isDisposed || o.end.isDisposed) return false;
    const buf = this.term.buffer.active;
    const lines: string[] = [];
    for (let y = o.start.line; y < o.end.line; y++) lines.push(buf.getLine(y)?.translateToString(true) ?? "");
    void writeClipboard(lines.join("\n").replace(/\n+$/, ""));
    return true;
  }

  /** Scroll to the previous or next prompt relative to the top of the viewport. */
  jumpPrompt(dir: -1 | 1) {
    const top = this.term.buffer.active.viewportY;
    const lines = this.prompts.filter((m) => !m.isDisposed).map((m) => m.line);
    const target = dir < 0 ? [...lines].reverse().find((l) => l < top) : lines.find((l) => l > top);
    if (target !== undefined) this.term.scrollToLine(target);
    else if (dir > 0) this.term.scrollToBottom();
  }

  /** Put the terminal into `container` (first call opens it). */
  attach(container: HTMLElement) {
    if (this.el.parentElement !== container) container.appendChild(this.el);
    if (!this.opened) {
      this.term.open(this.el);
      this.opened = true;
      // Ligatures must load before WebGL so its glyph atlas is built with them.
      this.setLigatures(this.config.terminal.ligatures);
      this.loadRenderer();
    }
    this.scheduleFit();
  }

  private loadRenderer() {
    if (this.config.terminal.renderer === "dom") return this.events.info({ renderer: "dom" });
    try {
      const webgl = new WebglAddon();
      webgl.onContextLoss(() => this.fallbackToDom());
      this.term.loadAddon(webgl);
      this.webgl = webgl;
      this.events.info({ renderer: "webgl" });
    } catch {
      // shortcut: falls back only on load failure or context loss, not on slow frames; add a frame-time probe if users report jank.
      this.fallbackToDom();
    }
  }

  private setLigatures(on: boolean) {
    if (on === (this.ligatures !== null)) return;
    if (on) {
      try {
        this.ligatures = new LigaturesAddon();
        this.term.loadAddon(this.ligatures);
      } catch {
        this.ligatures = null;
      }
    } else {
      this.ligatures?.dispose();
      this.ligatures = null;
    }
    if (this.webgl) {
      // Rebuild the WebGL atlas so the change shows.
      this.webgl.dispose();
      this.webgl = null;
      this.loadRenderer();
    }
  }

  /** Drop WebGL and keep going on the DOM renderer; the buffer is untouched. */
  fallbackToDom() {
    this.webgl?.dispose();
    this.webgl = null;
    this.events.info({ renderer: "dom" });
    this.term.refresh(0, this.term.rows - 1);
  }

  /** Test hook for the renderer fallback (ticket M1-03). */
  loseContextForTest() {
    const canvas = this.el.querySelector("canvas");
    const gl = canvas?.getContext("webgl2");
    gl?.getExtension("WEBGL_lose_context")?.loseContext();
  }

  scheduleFit() {
    cancelAnimationFrame(this.resizeFrame);
    this.resizeFrame = requestAnimationFrame(() => {
      if (!this.opened || !this.el.isConnected || this.el.clientWidth === 0) return;
      this.fit.fit();
      const { cols, rows } = this.term;
      if (cols === this.lastSize.cols && rows === this.lastSize.rows) return;
      this.lastSize = { cols, rows };
      this.events.info({ cols, rows });
      if (this.sessionId !== null) void sessionResize(this.sessionId, cols, rows);
    });
  }

  async start() {
    // A restored remote Pane waits for Reconnect (ADR 0016).
    if (this.profile) return this.held ? undefined : this.connectSsh();
    const { cols, rows } = this.term;
    const shell = this.startIn ? { ...this.config.shell, cwd: this.startIn } : this.config.shell;
    this.adopt(await sessionOpen(shell, cols, rows, (e) => this.onEvent(e)));
    this.lastSize = { cols, rows };
  }

  private disposed = false;
  private connecting = false;

  /** Keep a newly opened Session, unless the Pane was closed while it was opening. */
  private adopt(id: number): boolean {
    if (this.disposed) {
      void sessionClose(id);
      return false;
    }
    this.sessionId = id;
    return true;
  }

  /** The prompt shown in this Pane, if any; cancelled if the Pane closes. */
  private promptId: number | null = null;

  /** (Re)connect a Telnet Pane; `accepted` once the user has read the plaintext warning. */
  private async connectTelnet(p: Profile, accepted: boolean) {
    if (!p.plain_ok && !accepted) return this.events.info({ ssh: { phase: "plain" }, exited: false, login: null });
    this.connecting = true;
    this.events.info({ ssh: { phase: "connecting" }, exited: false, login: null });
    const { cols, rows } = this.term;
    try {
      const id = await telnetOpen(p, accepted, cols, rows, { onEvent: (e) => this.onEvent(e), onAuthenticating: () => {}, onPrompt: (id, prompt) => this.showPrompt(id, prompt), onTor: (tor) => this.events.info({ tor }) }, this.opts);
      if (!this.adopt(id)) return;
      this.lastSize = { cols, rows };
      this.events.info({ ssh: null, tor: null, session: id, cwd: null, settled: false });
      this.events.connected();
      if (this.events.isActive()) this.focus();
    } catch (e) {
      if (!this.disposed) this.events.info({ ssh: failureState(e), tor: null });
    } finally {
      this.connecting = false;
    }
  }

  /** (Re)open a serial Pane's port (M7-02). While the device is unplugged, it waits for it to
   * come back, up to a minute; any other failure shows at once. */
  private async connectSerial(p: Profile) {
    this.connecting = true;
    this.events.info({ ssh: { phase: "connecting" }, exited: false, login: null });
    const open = () => serialOpen(p.id, !!this.opts.burner, { onEvent: (e) => this.onEvent(e), onAuthenticating: () => {}, onPrompt: () => {} });
    try {
      let id: number | undefined;
      for (const end = Date.now() + SERIAL_WAIT_MS; id === undefined; ) {
        try {
          id = await open();
        } catch (e) {
          if (this.disposed || Date.now() > end || !deviceGone(e)) throw e;
          this.events.info({ ssh: { phase: "connecting", again: true } });
          await new Promise((r) => setTimeout(r, 1000));
        }
      }
      if (!this.adopt(id)) return;
      // A line ending chosen in the Pane outlives a reconnect.
      if (this.enter) void serialLineEnding(id, this.enter);
      this.events.info({ ssh: null, tor: null, session: id, cwd: null, settled: true });
      this.events.connected();
      if (this.events.isActive()) this.focus();
    } catch (e) {
      if (!this.disposed) this.events.info({ ssh: failureState(e), tor: null });
    } finally {
      this.connecting = false;
    }
  }

  /** Connect after the user accepted the plaintext warning. */
  connectPlain() {
    const p = this.profile;
    if (p?.protocol === "telnet" && this.sessionId === null && !this.connecting && !this.disposed) void this.connectTelnet(p, true);
  }

  /** (Re)connect a remote Pane. SSH questions (passwords, passphrases, codes) arrive as prompts. */
  async connectSsh() {
    const p = this.profile;
    if (!p || this.sessionId !== null || this.connecting || this.disposed) return;
    if (p.protocol === "telnet") return this.connectTelnet(p, false);
    if (p.protocol === "serial") return this.connectSerial(p);
    this.connecting = true;
    this.events.info({ ssh: { phase: "connecting" }, exited: false, login: null, forwards: {}, x11: null });
    const { cols, rows } = this.term;
    try {
      const { id, method } = await sshOpen(p.id, cols, rows, {
        onEvent: (e) => this.onEvent(e),
        onAuthenticating: () => this.events.info({ ssh: { phase: "authenticating" } }),
        onPrompt: (id, prompt) => this.showPrompt(id, prompt),
        onTor: (tor) => this.events.info({ tor }),
        onForward: (f) => this.events.forward(f),
        onX11: (x11) => this.events.info({ x11 }),
      }, this.opts);
      if (!this.adopt(id)) return;
      this.lastSize = { cols, rows };
      this.events.info({ ssh: null, tor: null, login: method, session: id, cwd: null, settled: false });
      this.events.connected();
      void this.firstPrompt().then(() => {
        if (this.sessionId !== id || this.disposed) return;
        this.events.info({ settled: true });
        if (p.follow) this.typeLine(FOLLOW_LINES[p.follow]);
      });
      if (this.events.isActive()) this.focus();
    } catch (e) {
      if (!this.disposed) this.events.info({ ssh: failureState(e), tor: null });
    } finally {
      this.connecting = false;
      this.promptId = null;
    }
  }

  private showPrompt(id: number, prompt: SshPrompt) {
    if (this.disposed) return void sshPromptAnswer(id, null);
    this.promptId = id;
    this.events.info({ ssh: { phase: "prompt", id, prompt } });
  }

  /** Answer the prompt shown in this Pane; `null` cancels the login. */
  answerPrompt(id: number, answer: { values: string[]; save: boolean } | null) {
    if (id !== this.promptId) return;
    this.promptId = null;
    if (answer) this.events.info({ ssh: { phase: "authenticating" } });
    void sshPromptAnswer(id, answer);
  }

  private onEvent(e: SessionEvent) {
    if (e.kind === "data") {
      this.events.activity();
      if (this.watchers.size) this.watch(e.bytes);
      const n = e.bytes.length;
      // Ack only once xterm has parsed the bytes: that is what keeps the UI responsive.
      this.term.write(e.bytes, () => {
        this.ack(n);
        this.outputSeen?.();
      });
    } else {
      this.events.info({ exited: true, exitCode: e.code, session: null });
      const what = this.profile && e.code === null ? "Disconnected" : "Session ended";
      this.term.write(`\r\n\x1b[2m${what}${e.code !== null ? ` with code ${e.code}` : ""}.\x1b[0m\r\n`);
      // The backend still holds the ended Session (and for SSH, its connection): release it.
      if (this.sessionId !== null) void sessionClose(this.sessionId);
      this.sessionId = null;
    }
  }

  private ack(n: number) {
    this.pendingAck += n;
    const flush = () => {
      if (this.ackTimer !== null) clearTimeout(this.ackTimer);
      this.ackTimer = null;
      const bytes = this.pendingAck;
      this.pendingAck = 0;
      if (bytes && this.sessionId !== null) void sessionAck(this.sessionId, bytes);
    };
    if (this.pendingAck >= ACK_BATCH) flush();
    else if (this.ackTimer === null) this.ackTimer = window.setTimeout(flush, 30);
  }

  /** Type `line` and Enter into the shell, as if the user had. */
  private promptSeen: (() => void) | null = null;
  private outputSeen: (() => void) | null = null;

  /**
   * Resolves at the first prompt: a prompt mark (OSC 133) if the shell sends one, else once
   * output has been quiet for 400 ms; at most 10 s. shortcut: a login banner that pauses for
   * 400 ms counts as the prompt; fine for an offer and the follow line, which only needs a
   * shell reading input.
   */
  private firstPrompt(): Promise<void> {
    return new Promise((resolve) => {
      let quiet = 0;
      const done = () => {
        window.clearTimeout(quiet);
        window.clearTimeout(limit);
        this.promptSeen = this.outputSeen = null;
        resolve();
      };
      const limit = window.setTimeout(done, 10_000);
      this.promptSeen = done;
      this.outputSeen = () => {
        window.clearTimeout(quiet);
        quiet = window.setTimeout(done, 400);
      };
      this.outputSeen();
    });
  }

  typeLine(line: string) {
    this.send(enc.encode(line + "\r"));
  }

  /** This Pane and the Panes its input is broadcast to. */
  /** How many Panes a paste reaches: one when it is `solo`. */
  receivers(solo = false) {
    return solo ? 1 : 1 + this.events.fanout().length;
  }

  /** xterm says the data it emits next was typed or pasted. Only that is broadcast: its own
   * replies (cursor and mouse reports, focus events) answer this Pane's output and must never
   * reach another Session. */
  private byUser = false;
  private pasting = false;
  /** The paste landing now is to stay in this Pane (PasteOpts.solo). */
  private solo = false;

  /** What xterm emits: to this Session, and when the user typed or pasted it, to each Pane it
   * is broadcast to. */
  private input(bytes: Uint8Array) {
    // What xterm sends for a mouse or wheel event (mouse reports, wheel as arrow keys, alt-click
    // cursor moves) is about this Pane's screen: window.event is the event being dispatched.
    const byUser = this.byUser && (this.pasting || !(window.event instanceof MouseEvent));
    this.byUser = false;
    this.send(bytes);
    if (byUser && !isMouseReport(bytes)) this.recorder?.feed(keys.decode(bytes));
    if (byUser && !this.solo && !isMouseReport(bytes)) for (const h of this.events.fanout()) h.send(bytes);
  }

  /** A Macro being recorded from this Pane's keys (M6-07). */
  recorder: Recorder | null = null;

  /** The line under the cursor, as shown: whether typed text echoed. */
  cursorLine(): string {
    const b = this.term.buffer.active;
    return b.getLine(b.baseY + b.cursorY)?.translateToString(true) ?? "";
  }

  private watchers = new Set<{ seen: string; text: string; done: (ok: boolean) => void }>();
  private shown = new TextDecoder();

  /** Resolves true once `text` appears in output that arrives after the call, false after `ms`
   * or when the Pane closes. */
  waitFor(text: string, ms: number): Promise<boolean> {
    return new Promise((resolve) => {
      const w = {
        seen: "",
        text,
        done: (ok: boolean) => {
          clearTimeout(timer);
          this.watchers.delete(w);
          resolve(ok);
        },
      };
      const timer = setTimeout(() => w.done(false), ms);
      this.watchers.add(w);
    });
  }

  private watch(bytes: Uint8Array) {
    const text = plainText(this.shown.decode(bytes, { stream: true }));
    for (const w of [...this.watchers]) {
      // Kept to what a match could still span.
      w.seen = (w.seen + text).slice(-(w.text.length + 4096));
      if (w.seen.includes(w.text)) w.done(true);
    }
  }

  send(bytes: Uint8Array) {
    if (this.sessionId !== null) void sessionWrite(this.sessionId, bytes);
  }

  setTheme(theme: Theme, rule: string) {
    this.term.options.theme = xtermTheme(theme, rule);
  }

  setConfig(config: Config) {
    const prev = this.config.terminal;
    this.config = config;
    const t = config.terminal;
    const o = this.term.options;
    o.fontFamily = fontStack(t.font_family);
    o.fontSize = t.font_size;
    o.lineHeight = t.line_height;
    o.cursorStyle = t.cursor_style;
    o.cursorBlink = t.cursor_blink;
    o.scrollback = t.scrollback;
    o.rightClickSelectsWord = t.right_click === "select-word";
    if (prev.ligatures !== t.ligatures && this.opened) this.setLigatures(t.ligatures);
    if (prev.renderer !== t.renderer && this.opened) {
      if (t.renderer === "dom") this.fallbackToDom();
      else if (!this.webgl) this.loadRenderer();
    }
    this.scheduleFit();
  }

  focus() {
    this.term.focus();
  }

  dispose() {
    this.disposed = true;
    for (const w of [...this.watchers]) w.done(false);
    this.recorder = null;
    if (this.promptId !== null) void sshPromptAnswer(this.promptId, null);
    cancelAnimationFrame(this.resizeFrame);
    if (this.ackTimer !== null) clearTimeout(this.ackTimer);
    if (this.sessionId !== null) void sessionClose(this.sessionId);
    this.sessionId = null;
    this.disposables.forEach((d) => d.dispose());
    this.term.dispose();
    this.el.remove();
  }
}

const hosts = new Map<string, TermHost>();

export function getHost(paneId: string): TermHost | undefined {
  return hosts.get(paneId);
}

/** What a connect overlay drives: a terminal's TermHost, or an FTP Pane's connector. */
export type Remote = {
  /** `again`: after a dropped connection (FTP reconnects by itself, once per drop). */
  connectSsh(again?: boolean): void | Promise<void>;
  connectPlain(): void;
  answerPrompt(id: number, answer: { values: string[]; save: boolean } | null): void;
  /** Ends its Session when the Pane closes; a Pane only moving in a split keeps it. */
  dispose?(): void;
};

/** FTP and desktop Panes, which have no terminal (files/ftp-pane.tsx, desktop/desktop-pane.tsx). */
export const remotes = new Map<string, Remote>();

export const remote = (paneId: string): Remote | undefined => hosts.get(paneId) ?? remotes.get(paneId);

export function createHost(paneId: string, make: () => TermHost): TermHost {
  let h = hosts.get(paneId);
  if (!h) {
    h = make();
    hosts.set(paneId, h);
    void h.start();
  }
  return h;
}

export function disposeHost(paneId: string) {
  hosts.get(paneId)?.dispose();
  hosts.delete(paneId);
  remotes.get(paneId)?.dispose?.();
}

export function allHosts(): IterableIterator<TermHost> {
  return hosts.values();
}
