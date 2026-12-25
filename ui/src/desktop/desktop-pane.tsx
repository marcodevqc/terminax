// An RDP or VNC Profile's Pane (M7-05, M7-07): the remote desktop on a canvas, keys and pointer
// sent while it has focus. Logging in goes through the same overlay as SSH (plaintext warning,
// certificate question, password prompt). The connector outlives the component, so a Pane that
// only moves in a split keeps its Session; closing the Pane ends it.

import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { Eye, Keyboard, Maximize, Minimize2, Scaling } from "lucide-react";
import { Button } from "@/components/ui/button";
import { readClipboard, writeClipboard } from "@/lib/clipboard";
import { failureState, sessionClose, sshPromptAnswer } from "@/lib/ipc";
import { address, defaultDesktop, protocolTag } from "@/profiles/model";
import { useStore } from "@/store";
import { remotes, type Remote } from "@/terminal/host";
import { SshOverlay } from "@/terminal/ssh-overlay";
import { desktopAck, desktopInput, desktopOpen, type DesktopInput } from "./ipc";

/** One wheel notch, in the units desktop.rs takes. */
const NOTCH = 120;

type View = { width: number; height: number; name: string; fit: boolean; viewOnly: boolean };

class DesktopConnector implements Remote {
  readonly canvas = document.createElement("canvas");
  private ctx = this.canvas.getContext("2d")!;
  session: number | null = null;
  view: View;
  private listeners = new Set<() => void>();
  private busy = false;
  private justAccepted = false;
  private plainAccepted = false;
  private promptId: number | null = null;
  private wheel = 0;
  private moved: { x: number; y: number } | null = null;
  /** The clipboard text last sent or received, so the same text is not sent back. */
  private clip = "";
  disposed = false;

  constructor(private paneId: string) {
    const p = useStore.getState().paneProfiles[paneId];
    this.view = { width: 0, height: 0, name: "", fit: true, viewOnly: !!p?.desktop?.view_only };
    const c = this.canvas;
    c.tabIndex = 0;
    c.className = "block outline-none";
    c.setAttribute("role", "img");
    c.setAttribute("aria-roledescription", "remote desktop");
    c.addEventListener("keydown", (e) => this.key(e, true));
    c.addEventListener("keyup", (e) => this.key(e, false));
    c.addEventListener("pointermove", (e) => this.move(e));
    c.addEventListener("pointerdown", (e) => {
      c.focus();
      c.setPointerCapture(e.pointerId);
      this.move(e);
      this.send({ kind: "button", button: e.button, down: true });
      e.preventDefault();
    });
    c.addEventListener("pointerup", (e) => {
      this.move(e);
      this.send({ kind: "button", button: e.button, down: false });
    });
    c.addEventListener("contextmenu", (e) => e.preventDefault());
    c.addEventListener("wheel", (e) => this.scroll(e), { passive: false });
    c.addEventListener("focus", () => void this.syncClipboard());
    // Keys held as focus leaves would stay down on the desktop.
    c.addEventListener("blur", () => this.send({ kind: "release-all" }));
  }

  subscribe = (l: () => void) => (this.listeners.add(l), () => void this.listeners.delete(l));
  private setView(v: Partial<View>) {
    this.view = { ...this.view, ...v };
    this.listeners.forEach((l) => l());
  }
  setFit = (fit: boolean) => this.setView({ fit });
  setViewOnly = (viewOnly: boolean) => {
    if (viewOnly) this.send({ kind: "release-all" });
    this.setView({ viewOnly });
  };

  private info(i: Parameters<ReturnType<typeof useStore.getState>["setPaneInfo"]>[1]) {
    if (!this.disposed) useStore.getState().setPaneInfo(this.paneId, i);
  }
  private get profile() {
    return useStore.getState().paneProfiles[this.paneId];
  }
  private get clipboardOn() {
    return !!this.profile?.desktop?.clipboard && !useStore.getState().paneOpts[this.paneId]?.burner;
  }

  send(i: DesktopInput) {
    if (this.session === null) return;
    const pointer = i.kind === "key" || i.kind === "text" || i.kind === "move" || i.kind === "button" || i.kind === "wheel";
    if (pointer && this.view.viewOnly) return;
    void desktopInput(this.session, i).catch(() => {});
  }

  private key(e: KeyboardEvent, down: boolean) {
    if (e.isComposing) return;
    e.preventDefault();
    this.send({ kind: "key", code: e.code, key: e.key, down });
  }

  /** Desktop pixels under the pointer, whatever the canvas is scaled to. */
  private at(e: MouseEvent) {
    const r = this.canvas.getBoundingClientRect();
    const clamp = (v: number, max: number) => Math.min(Math.max(0, Math.floor(v)), Math.max(0, max - 1));
    return { x: clamp(((e.clientX - r.left) * this.canvas.width) / (r.width || 1), this.canvas.width), y: clamp(((e.clientY - r.top) * this.canvas.height) / (r.height || 1), this.canvas.height) };
  }

  private move(e: PointerEvent) {
    // One move per frame: a pointer reports far more often than a desktop redraws.
    const first = !this.moved;
    this.moved = this.at(e);
    if (e.type !== "pointermove") return this.flushMove();
    if (first) requestAnimationFrame(() => this.flushMove());
  }
  private flushMove() {
    if (!this.moved) return;
    this.send({ kind: "move", ...this.moved });
    this.moved = null;
  }

  private scroll(e: WheelEvent) {
    e.preventDefault();
    const vertical = Math.abs(e.deltaY) >= Math.abs(e.deltaX);
    const delta = vertical ? -e.deltaY : e.deltaX;
    // Lines and pages count as notches; pixels as 100 per notch, as browsers scroll.
    this.wheel += (e.deltaMode === 0 ? delta / 100 : e.deltaMode === 1 ? delta / 3 : delta) * NOTCH;
    const notches = Math.trunc(this.wheel / NOTCH);
    if (!notches) return;
    this.wheel -= notches * NOTCH;
    this.send({ kind: "wheel", vertical, units: Math.max(-10, Math.min(10, notches)) * NOTCH });
  }

  private async syncClipboard() {
    if (!this.clipboardOn || this.session === null) return;
    const text = await readClipboard();
    if (text && text !== this.clip) {
      this.clip = text;
      this.send({ kind: "clipboard", text });
    }
  }

  /** The Pane's size: RDP asks the server for it; VNC keeps its own and the canvas scales. */
  resize(w: number, h: number) {
    if (this.profile?.protocol !== "rdp" || this.session === null || w < 200 || h < 200) return;
    if (Math.abs(w - this.view.width) < 8 && Math.abs(h - this.view.height) < 8) return;
    this.send({ kind: "resize", w, h });
  }

  /** (Re)connect at `size`, the Pane's. */
  async connectSsh(again = false, size?: { w: number; h: number }) {
    const p = this.profile;
    if (!p || this.busy || this.disposed || this.session !== null) return;
    if (p.protocol === "vnc" && !p.plain_ok && !this.justAccepted && !again) return this.info({ ssh: { phase: "plain" }, session: null });
    this.justAccepted = false;
    this.busy = true;
    this.info({ ssh: { phase: "connecting", again }, exited: false });
    const box = this.canvas.parentElement?.getBoundingClientRect();
    const w = size?.w ?? Math.round(box?.width || 1280);
    const h = size?.h ?? Math.round(box?.height || 800);
    try {
      const s = await desktopOpen(
        p,
        this.plainAccepted,
        w,
        h,
        {
          onFrame: (x, y, fw, fh, rgba) => this.ctx.putImageData(new ImageData(rgba, fw, fh), x, y),
          onDone: () => requestAnimationFrame(() => this.session !== null && void desktopAck(this.session).catch(() => {})),
          onResize: (rw, rh) => this.size(rw, rh),
          onClipboard: (text) => {
            if (!this.clipboardOn) return;
            this.clip = text;
            void writeClipboard(text).catch(() => {});
          },
          onEnd: (why) => this.ended(why),
          onAuthenticating: () => this.info({ ssh: { phase: "authenticating" } }),
          onPrompt: (id, prompt) => {
            if (this.disposed) return void sshPromptAnswer(id, null);
            this.promptId = id;
            this.info({ ssh: { phase: "prompt", id, prompt } });
          },
          onTor: (tor) => this.info({ tor }),
        },
        useStore.getState().paneOpts[this.paneId],
      );
      if (this.disposed) return void sessionClose(s.id);
      this.session = s.id;
      this.size(s.width, s.height);
      this.setView({ name: s.name });
      this.info({ ssh: null, tor: null, session: s.id, settled: true });
      if (!useStore.getState().paneOpts[this.paneId]?.burner) void useStore.getState().refreshRecent();
      if (document.activeElement === document.body || this.canvas.parentElement?.contains(document.activeElement)) this.canvas.focus();
    } catch (e) {
      this.info({ ssh: failureState(e), tor: null });
    } finally {
      this.busy = false;
      this.promptId = null;
    }
  }

  private size(w: number, h: number) {
    if (this.canvas.width !== w || this.canvas.height !== h) [this.canvas.width, this.canvas.height] = [w, h];
    this.setView({ width: w, height: h });
  }

  private ended(why: string | null) {
    if (this.session === null) return;
    void sessionClose(this.session);
    this.session = null;
    this.info({ session: null, ssh: { phase: "failed", reason: why ? `The desktop Session ended: ${why}.` : "The desktop Session ended." } });
  }

  connectPlain() {
    this.justAccepted = this.plainAccepted = true;
    void this.connectSsh();
  }

  answerPrompt(id: number, answer: { values: string[]; save: boolean } | null) {
    if (id !== this.promptId) return;
    this.promptId = null;
    if (answer) this.info({ ssh: { phase: "authenticating" } });
    void sshPromptAnswer(id, answer);
  }

  dispose() {
    this.disposed = true;
    if (this.session !== null) void sessionClose(this.session);
    this.session = null;
    remotes.delete(this.paneId);
    connectors.delete(this.paneId);
  }
}

const connectors = new Map<string, DesktopConnector>();

function connector(paneId: string): DesktopConnector {
  let c = connectors.get(paneId);
  if (!c) {
    c = new DesktopConnector(paneId);
    connectors.set(paneId, c);
    remotes.set(paneId, c);
    const phase = useStore.getState().panes[paneId]?.ssh?.phase;
    // A restored Pane connects only when asked (ADR 0016); the first connect waits for layout.
    if (phase !== "restored" && phase !== "missing") requestAnimationFrame(() => void c!.connectSsh());
  }
  return c;
}

export function DesktopPane({ paneId, active }: { paneId: string; active: boolean }) {
  const profile = useStore((s) => s.paneProfiles[paneId]);
  const ssh = useStore((s) => s.panes[paneId]?.ssh ?? null);
  const burner = useStore((s) => !!s.paneOpts[paneId]?.burner);
  const [c] = useState(() => connector(paneId));
  const view = useSyncExternalStore(c.subscribe, () => c.view);
  const box = useRef<HTMLDivElement>(null);
  const root = useRef<HTMLDivElement>(null);
  const [full, setFull] = useState(false);

  useEffect(() => {
    box.current?.appendChild(c.canvas);
    return () => c.canvas.remove();
  }, [c]);

  useEffect(() => {
    if (active && !ssh) c.canvas.focus({ preventScroll: true });
  }, [active, ssh, c]);

  // RDP follows the Pane's size, once it settles.
  useEffect(() => {
    const el = box.current;
    if (!el) return;
    let t: ReturnType<typeof setTimeout>;
    const ro = new ResizeObserver(([e]) => {
      clearTimeout(t);
      const { width, height } = e!.contentRect;
      t = setTimeout(() => c.resize(Math.round(width), Math.round(height)), 400);
    });
    ro.observe(el);
    return () => (clearTimeout(t), ro.disconnect());
  }, [c]);

  useEffect(() => {
    const on = () => setFull(document.fullscreenElement === root.current);
    document.addEventListener("fullscreenchange", on);
    return () => document.removeEventListener("fullscreenchange", on);
  }, []);

  const spec = profile?.desktop ?? defaultDesktop();
  const vnc = profile?.protocol === "vnc";
  const live = !ssh && c.session !== null;
  const label = profile ? `${profile.name || profile.host}, ${protocolTag(profile.protocol).toUpperCase()} desktop${view.width ? ` ${view.width} by ${view.height}` : ""}` : "Remote desktop";
  c.canvas.setAttribute("aria-label", `${label}. Keys and pointer go to the desktop while it has focus.`);
  c.canvas.style.cssText = view.fit ? "max-width:100%;max-height:100%;width:auto;height:auto;margin:auto" : "";
  c.canvas.style.cursor = view.viewOnly ? "default" : "crosshair";

  return (
    <div ref={root} className="relative flex h-full w-full min-w-0 flex-col bg-[var(--color-paper-3)]">
      <div ref={box} className={`relative flex min-h-0 flex-1 ${view.fit ? "items-center justify-center overflow-hidden" : "overflow-auto"}`} />
      {live && (
        <div role="toolbar" aria-label="Desktop" className="flex h-8 shrink-0 items-center gap-[var(--space-2xs)] border-t border-border bg-background px-[var(--space-xs)] text-[length:var(--text-xs)] text-muted-foreground">
          <span className="min-w-0 truncate font-mono" title={profile ? address(profile) : undefined}>
            {view.name || (profile ? address(profile) : "")}
            {view.width > 0 && <span className="ml-[var(--space-xs)] tabular-nums">{view.width}×{view.height}</span>}
          </span>
          {spec.clipboard && !burner && <span className="hidden sm:inline">· clipboard shared</span>}
          <span className="flex-1" />
          <Button size="xs" variant="ghost" disabled={view.viewOnly} onClick={() => (c.send({ kind: "ctrl-alt-del" }), c.canvas.focus())} title="Send Ctrl+Alt+Del to the desktop: this computer keeps the keys for itself">
            <Keyboard aria-hidden /> Ctrl+Alt+Del
          </Button>
          <Button size="xs" variant="ghost" className="aria-pressed:bg-muted aria-pressed:text-foreground" aria-pressed={!view.fit} onClick={() => c.setFit(!view.fit)} title={view.fit ? "Show at actual size, scrolling" : "Scale the desktop to fit the Pane"}>
            <Scaling aria-hidden /> {view.fit ? "Fit" : "1:1"}
          </Button>
          {vnc && (
            <Button size="xs" variant="ghost" className="aria-pressed:bg-muted aria-pressed:text-foreground" aria-pressed={view.viewOnly} disabled={spec.view_only} onClick={() => c.setViewOnly(!view.viewOnly)} title={spec.view_only ? "This Profile is view only" : view.viewOnly ? "Send keys and pointer again" : "Watch only: send no keys or pointer"}>
              <Eye aria-hidden /> View only
            </Button>
          )}
          <Button size="xs" variant="ghost" onClick={() => void (full ? document.exitFullscreen() : root.current?.requestFullscreen())} title={full ? "Leave full screen (Esc)" : "Full screen"}>
            {full ? <Minimize2 aria-hidden /> : <Maximize aria-hidden />}
            <span className="sr-only">{full ? "Leave full screen" : "Full screen"}</span>
          </Button>
        </div>
      )}
      {profile && ssh && <SshOverlay paneId={paneId} profile={profile} state={ssh} active={active} />}
    </div>
  );
}
