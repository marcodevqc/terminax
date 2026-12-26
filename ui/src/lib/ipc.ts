// Typed wrappers over the Tauri commands. Outside Tauri (plain browser, for design review and
// screenshots) a small demo backend stands in so the UI still renders and echoes input.

import { Channel, invoke } from "@tauri-apps/api/core";
import type { Config, ShellSpec, Theme } from "@/theme/types";
import { DEFAULT_CONFIG } from "@/theme/types";
import type { Forward, Profile, Route, SharedLogin } from "@/profiles/model";
import builtinThemes from "../../../crates/terminax-core/src/themes.json";
import type { Snippet } from "@/snippets/model";
import type { Rules } from "@/highlights/model";

export const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export type SessionEvent = { kind: "data"; bytes: Uint8Array } | { kind: "exit"; code: number | null };

export type Loaded = { config: Config; warning: string | null };

export async function sessionOpen(shell: ShellSpec, cols: number, rows: number, onEvent: (e: SessionEvent) => void): Promise<number> {
  if (!inTauri) return demo.open(onEvent);
  const ch = new Channel<ArrayBuffer | { exit: number | null }>();
  ch.onmessage = (m) => {
    if (m instanceof ArrayBuffer) onEvent({ kind: "data", bytes: new Uint8Array(m) });
    else onEvent({ kind: "exit", code: m.exit });
  };
  return invoke<number>("session_open", { shell, cols, rows, onEvent: ch });
}

export function sessionWrite(id: number, bytes: Uint8Array): Promise<void> {
  if (!inTauri) return demo.write(id, bytes);
  return invoke("session_write", bytes, { headers: { "x-session": String(id) } });
}

export const sessionResize = (id: number, cols: number, rows: number) =>
  inTauri ? invoke<void>("session_resize", { id, cols, rows }) : Promise.resolve();
export const sessionAck = (id: number, bytes: number) => (inTauri ? invoke<void>("session_ack", { id, bytes }) : Promise.resolve());
export const sessionClose = (id: number) => (inTauri ? invoke<void>("session_close", { id }) : Promise.resolve());

export const configLoad = () =>
  inTauri ? invoke<Loaded>("config_load") : Promise.resolve<Loaded>({ config: structuredClone(DEFAULT_CONFIG), warning: null });
export const configSave = (config: Config) => (inTauri ? invoke<void>("config_save", { config }) : Promise.resolve());

export const themesList = () =>
  inTauri ? invoke<Theme[]>("themes_list") : Promise.resolve((builtinThemes as Theme[]).map((t) => ({ ...t, builtin: true })));
export const themeImport = (fileName: string, data: Uint8Array) =>
  inTauri ? invoke<Theme>("theme_import", { fileName, data: Array.from(data) }) : Promise.reject(new Error("Importing themes needs the desktop app."));
export const themeDelete = (id: string) => (inTauri ? invoke<void>("theme_delete", { id }) : Promise.resolve());

export type VaultStatus = { exists: boolean; unlocked: boolean; keychain: boolean };

export const vaultStatus = () => (inTauri ? invoke<VaultStatus>("vault_status") : demoVault.status());
export const vaultCreate = (password: string) => (inTauri ? invoke<void>("vault_create", { password }) : demoVault.create(password));
export const vaultUnlock = (password: string) => (inTauri ? invoke<void>("vault_unlock", { password }) : demoVault.unlock(password));
export const vaultUnlockKeychain = () => (inTauri ? invoke<boolean>("vault_unlock_keychain") : Promise.resolve(false));
export const vaultLock = () => (inTauri ? invoke<void>("vault_lock") : demoVault.lock());
export const vaultChangePassword = (current: string, next: string) =>
  inTauri ? invoke<void>("vault_change_password", { current, new: next }) : demoVault.change(current, next);
export const vaultSetKeychain = (enabled: boolean) =>
  inTauri ? invoke<void>("vault_set_keychain", { enabled }) : Promise.reject(new Error("The system keychain needs the desktop app."));

/** What the backend reports when an SSH connection does not become a Session (ssh.rs `Failure`). */
type Failure =
  | { kind: "unknown-host"; host: string; port: number; keyType: string; fingerprint: string; key: string }
  | { kind: "changed-host"; host: string; port: number; keyType: string; fingerprint: string; knownFingerprint: string }
  | { kind: "auth-failed"; detail: string }
  | { kind: "cancelled" }
  | { kind: "unreachable" | "other"; reason: string };

/** A question the server or a key needs answered (ssh/auth.rs `Prompt`). Hidden fields are masked. */
export type SshPrompt = {
  /** The server asking, `user@host`: a Jump Host or the destination. */
  hop: string;
  title: string;
  instructions: string;
  fields: { label: string; echo: boolean }[];
  offerSave: boolean;
  error: string | null;
};

/** Where an SSH Pane stands before it has a Session. */
export type SshState =
  /** `again`: after a dropped connection. */
  | { phase: "connecting"; again?: boolean }
  | { phase: "authenticating" }
  | { phase: "prompt"; id: number; prompt: SshPrompt }
  /** `host` and `port` name the hop that answered: a Jump Host or the destination. */
  | { phase: "unknown-host"; host: string; port: number; keyType: string; fingerprint: string }
  | { phase: "changed-host"; host: string; port: number; keyType: string; fingerprint: string; knownFingerprint: string }
  | { phase: "failed"; reason: string }
  /** Telnet or plain FTP: asked before every connect unless the Profile says not to. */
  | { phase: "plain" }
  /** Restored after a restart: connects only when the user asks (ADR 0016). */
  | { phase: "restored" }
  /** Restored, but its Profile was deleted since. */
  | { phase: "missing" };

const capital = (s: string) => s.replace(/^./, (c) => c.toUpperCase());

export function failureState(e: unknown): SshState {
  const f = (typeof e === "object" && e && "kind" in e ? e : { kind: "other", reason: String(e) }) as Failure;
  switch (f.kind) {
    case "unknown-host":
      return { phase: "unknown-host", host: f.host, port: f.port, keyType: f.keyType, fingerprint: f.fingerprint };
    case "changed-host":
      return { phase: "changed-host", host: f.host, port: f.port, keyType: f.keyType, fingerprint: f.fingerprint, knownFingerprint: f.knownFingerprint };
    case "cancelled":
      return { phase: "failed", reason: "Not connected." };
    case "auth-failed":
      return { phase: "failed", reason: `No login method worked. ${capital(f.detail.replaceAll("; ", ". "))}.` };
    default:
      return { phase: "failed", reason: capital(f.reason) };
  }
}

export type Login = Profile["logins"][number];

/** route.rs `OpenOpts`: this one Session through Tor, as a Burner (ADR 0015), or a quick
 * connect's own Profile, which only a Burner may have. */
export type OpenOpts = { torOnce?: boolean; burner?: boolean; adhoc?: Profile };

/** Tor's start-up, as the built-in client reports it. */
export type TorProgress = { percent: number; phase: string };

/** ssh/forward.rs `Status`. */
export type ForwardStatus = { id: number; forward: Forward; connections: number } & ({ state: "starting" | "listening" | "stopped" } | { state: "failed"; reason: string });

type SshCallbacks = {
  onEvent: (e: SessionEvent) => void;
  onAuthenticating: () => void;
  onPrompt: (id: number, prompt: SshPrompt) => void;
  onTor?: (t: TorProgress) => void;
  onForward?: (f: ForwardStatus) => void;
  /** X11 forwarding is on, with this many windows' connections open (M7-03). */
  onX11?: (open: number) => void;
};

type Message = ArrayBuffer | { exit: number | null } | { status: string } | { prompt: { id: number; prompt: SshPrompt } } | { tor: TorProgress } | { forward: ForwardStatus } | { x11: number };

function channel(cb: SshCallbacks) {
  const ch = new Channel<Message>();
  ch.onmessage = (m) => {
    if (m instanceof ArrayBuffer) cb.onEvent({ kind: "data", bytes: new Uint8Array(m) });
    else if ("exit" in m) cb.onEvent({ kind: "exit", code: m.exit });
    else if ("prompt" in m) cb.onPrompt(m.prompt.id, m.prompt.prompt);
    else if ("tor" in m) cb.onTor?.(m.tor);
    else if ("forward" in m) cb.onForward?.(m.forward);
    else if ("x11" in m) cb.onX11?.(m.x11);
    else if ("status" in m) cb.onAuthenticating();
  };
  return ch;
}

/** Connect a Profile. Prompts arrive through `onPrompt`; answer each with `sshPromptAnswer`. */
export async function sshOpen(profileId: string, cols: number, rows: number, cb: SshCallbacks, opts: OpenOpts = {}): Promise<{ id: number; method: Login }> {
  // A Burner Session is never offered to save, as the backend does.
  if (!inTauri) return demoSsh.open(profileId, opts.burner ? { ...cb, onPrompt: (id, p) => cb.onPrompt(id, { ...p, offerSave: false }) } : cb, opts);
  return invoke<{ id: number; method: Login }>("ssh_open", { profileId, cols, rows, opts, onEvent: channel(cb) });
}

/** A Telnet Session for the Profile (ADR 0011); its output arrives like an SSH Session's. */
/** `p` is the Profile the warning was shown for; `acceptPlain` once the user accepted it. */
export async function telnetOpen(p: { id: string; host: string; port: number }, acceptPlain: boolean, cols: number, rows: number, cb: SshCallbacks, opts: OpenOpts = {}): Promise<number> {
  if (!inTauri) throw { kind: "other", reason: "Telnet needs the desktop app: the browser preview cannot open a socket." };
  return invoke<number>("telnet_open", { profileId: p.id, host: p.host, port: p.port, acceptPlain, cols, rows, opts, onEvent: channel(cb) });
}

/** A serial Session for a Serial Profile (M7-01); output arrives like any Session's. */
export async function serialOpen(profileId: string, burner: boolean, cb: SshCallbacks): Promise<number> {
  if (!inTauri) throw { kind: "other", reason: "Serial ports need the desktop app: the browser preview cannot open one." };
  return invoke<number>("serial_open", { profileId, burner, onEvent: channel(cb) });
}
export const serialBreak = (id: number) => (inTauri ? invoke<void>("serial_break", { id }) : Promise.resolve());
export const serialLineEnding = (id: number, enter: "cr" | "lf" | "cr-lf") => (inTauri ? invoke<void>("serial_line_ending", { id, enter }) : Promise.resolve());

/** A Session's port forwards (ADR 0017): changes arrive on its channel as `onForward`. */
export const forwardAdd = (session: number, forward: Forward) => (inTauri ? invoke<number>("forward_add", { session, forward }) : demoForwards.add(session, forward));
export const forwardRemove = (session: number, id: number) => (inTauri ? invoke<void>("forward_remove", { session, id }) : demoForwards.remove(session, id));
export const forwardSet = (session: number, id: number, on: boolean) => (inTauri ? invoke<void>("forward_set", { session, id, on }) : demoForwards.set(session, id, on));
export const forwardList = (session: number) => (inTauri ? invoke<ForwardStatus[]>("forward_list", { session }) : demoForwards.list(session));

/** The layout kept in the Vault for restoring (workspace.rs; ADR 0016). */
export type SavedPane = { type: "pane"; id: string; profile?: string | null; cwd?: string | null; files?: string | null };
export type SavedNode = SavedPane | { type: "split"; dir: "row" | "column"; children: SavedNode[]; sizes: number[] };
export type SavedWorkspace = { tabs: { title: string | null; layout: SavedNode; activePane: string; zoomed: boolean }[]; activeTab: number };
let demoSnippets: Snippet[] = [
  { id: "disk", name: "Disk use", body: "df -h {{path:/}}", tags: ["ops"], profiles: [], run: true, pinned: true },
  { id: "logs", name: "Follow a log", body: "sudo tail -f {{file:/var/log/syslog}}", tags: ["logs"], profiles: [], run: true, pinned: true },
];
export const snippetsList = () => (inTauri ? invoke<Snippet[]>("snippets_list") : Promise.resolve(structuredClone(demoSnippets)));
export const snippetsSave = (snippets: Snippet[]) => (inTauri ? invoke<void>("snippets_save", { snippets }) : Promise.resolve(void (demoSnippets = structuredClone(snippets))));

let demoRules: Rules = {
  highlights: [{ id: "deploy", pattern: "deploy@", regex: false, ignoreCase: false, color: "#7ee787", style: "text", profiles: [], enabled: true }],
  triggers: [{ id: "sudo", name: "sudo asks for a password", pattern: "[sudo] password for", regex: false, ignoreCase: false, action: { kind: "notify" }, profiles: [], allowed: [], enabled: true }],
};
export const rulesList = () => (inTauri ? invoke<Rules>("rules_list") : Promise.resolve(structuredClone(demoRules)));
export const rulesSave = (rules: Rules) => (inTauri ? invoke<void>("rules_save", { rules }) : Promise.resolve(void (demoRules = structuredClone(rules))));

let demoWorkspace: SavedWorkspace | null = null;
export const workspaceLoad = () => (inTauri ? invoke<SavedWorkspace | null>("workspace_load") : Promise.resolve(structuredClone(demoWorkspace)));
export const workspaceSave = (workspace: SavedWorkspace | null) => (inTauri ? invoke<void>("workspace_save", { workspace }) : Promise.resolve(void (demoWorkspace = structuredClone(workspace))));

// shortcut: browser-preview forwards. Port 3000 is "in use"; the rest listen at once.
const demoForwards = (() => {
  const live = new Map<number, { report: (f: ForwardStatus) => void; all: Map<number, ForwardStatus> }>();
  let next = 0;
  const put = (session: number, f: ForwardStatus) => {
    const s = live.get(session);
    if (!s) throw "That Session has ended";
    s.all.set(f.id, f);
    s.report(structuredClone(f));
  };
  const start = (session: number, id: number, forward: Forward) =>
    put(session, forward.listenPort === 3000 ? { id, forward, connections: 0, state: "failed", reason: "port 3000 is already in use on this computer" } : { id, forward, connections: 0, state: "listening" });
  return {
    attach(session: number, report: (f: ForwardStatus) => void, forwards: Forward[]) {
      live.set(session, { report, all: new Map() });
      for (const f of forwards) start(session, ++next, f);
    },
    add: async (session: number, forward: Forward) => {
      const id = ++next;
      start(session, id, forward);
      return id;
    },
    remove: async (session: number, id: number) => void live.get(session)?.all.delete(id),
    set: async (session: number, id: number, on: boolean) => {
      const f = live.get(session)?.all.get(id);
      if (!f) return;
      if (on) start(session, id, f.forward);
      else put(session, { id, forward: f.forward, connections: 0, state: "stopped" });
    },
    list: async (session: number) => [...(live.get(session)?.all.values() ?? [])],
  };
})();

const firstRoute = (chain: Profile[], opts: OpenOpts): Route => {
  if (opts.torOnce) return { kind: "tor" };
  const dest = chain[0]!.route;
  return dest && dest.kind !== "direct" ? dest : (chain[chain.length - 1]!.route ?? { kind: "direct" });
};

/** The preview's route: Tor reports its start-up (slowly with `?tor=slow`); proxies named
 * `bad-proxy*` refuse. */
async function demoRoute(route: Route, cb: SshCallbacks) {
  const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
  if (route.kind === "tor") {
    const step = new URLSearchParams(globalThis.location?.search).get("tor") === "slow" ? 1500 : 220;
    for (const [percent, phase] of [[5, "Connecting to the Tor network"], [30, "Loading the relay directory"], [70, "Building a circuit"], [100, "Done"]] as const) {
      cb.onTor?.({ percent, phase });
      await wait(step);
    }
  } else if (route.kind === "socks5" && route.host.startsWith("bad-proxy")) {
    await wait(300);
    throw { kind: "unreachable", reason: `the SOCKS5 proxy ${route.host}:${route.port} refused the connection` };
  }
}

/** `null` cancels the login. */
export const sshPromptAnswer = (id: number, answer: { values: string[]; save: boolean } | null) =>
  inTauri ? invoke<void>("ssh_prompt_answer", { id, answer }) : demoSsh.answer(id, answer);

/** Trust the key the server presented with `fingerprint`, the one the user was shown. */
export const knownHostTrust = (host: string, port: number, fingerprint: string, burner = false) =>
  inTauri ? invoke<void>("known_host_trust", { host, port, fingerprint, burner }) : demoSsh.trust(`${host}:${port}`, burner);

// shortcut: browser-preview SSH. The first contact with each hop asks for trust; hosts named
// "staging*" have a changed key; "mfa*" hosts ask for a password and then a code (any 6
// digits); others take "demo". Jump Hosts are walked like the backend does, outermost first.
const demoSsh = (() => {
  const trusted = new Set<string>();
  const burnerTrusted = new Set<string>();
  const waiting = new Map<number, (a: { values: string[]; save: boolean } | null) => void>();
  let next = 0;
  const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
  const ask = (cb: SshCallbacks, prompt: SshPrompt) =>
    new Promise<string[]>((resolve, reject) => {
      const id = ++next;
      waiting.set(id, (a) => (a ? resolve(a.values) : reject({ kind: "cancelled" })));
      cb.onPrompt(id, prompt);
    });
  const secret = (title: string, label: string, error: string | null) => ({ title, instructions: "", fields: [{ label, echo: false }], offerSave: true, error });
  return {
    async open(profileId: string, cb: SshCallbacks, opts: OpenOpts): Promise<{ id: number; method: Login }> {
      const all = opts.adhoc ? [opts.adhoc] : await demoProfiles.list();
      const chain: Profile[] = [];
      for (let id: string | null = opts.adhoc?.id ?? profileId; id; id = chain[chain.length - 1]!.jump) {
        const p = all.find((x) => x.id === id);
        if (!p) throw { kind: "other", reason: "the Jump Host Profile no longer exists" };
        chain.push(p);
      }
      await demoRoute(firstRoute(chain, opts), cb);
      let method: Login = "password";
      // Outermost Jump Host first, as the backend does.
      for (const [i, p] of chain.reverse().entries()) {
        await wait(400);
        const hostKey = { host: p.host, port: p.port, keyType: "ssh-ed25519" };
        if (p.host.startsWith("staging")) throw { kind: "changed-host", ...hostKey, fingerprint: "SHA256:Xn2v0dQ8pH6Jk1y9aTqLr4mWcZb7sEuNfGhI3oPdK5A", knownFingerprint: "SHA256:qF7cM2hR9tVw1xYz4LbN8eKd6sJpA3uG0iOoTnBmC5E" };
        if (!trusted.has(`${p.host}:${p.port}`) && !burnerTrusted.has(`${p.host}:${p.port}`)) throw { kind: "unknown-host", ...hostKey, fingerprint: "SHA256:jR4m9Qx2Lw7TzN1bVc8KdF5hYs3pGeA6uIoWnMtXq0E", key: "" };
        cb.onAuthenticating();
        method = await this.login(p, cb, i < chain.length - 1);
      }
      // A Burner Session remembers nothing, its trust included.
      if (opts.burner) for (const p of chain) burnerTrusted.delete(`${p.host}:${p.port}`);
      else demoProfiles.remember(profileId);
      const id = await demo.open(cb.onEvent);
      if (cb.onForward) demoForwards.attach(id, cb.onForward, chain[0]!.forwards ?? []);
      return { id, method };
    },
    async login(p: Profile, cb: SshCallbacks, isJump: boolean): Promise<Login> {
      const hop = `${p.user || "you"}@${p.host}`;
      const fail = (detail: string) => ({ kind: "auth-failed", detail: isJump ? `Jump Host ${hop}: ${detail}` : detail });
      if (p.host.startsWith("mfa")) {
        await ask(cb, { hop, title: "Two-step login", instructions: "", fields: [{ label: "Password: ", echo: false }], offerSave: false, error: null });
        const [code] = await ask(cb, { hop, title: "Two-step login", instructions: "Open your authenticator app.", fields: [{ label: "Verification code: ", echo: true }], offerSave: false, error: null });
        if (!/^\d{6}$/.test(code ?? "")) throw fail("keyboard-interactive: refused");
        return "keyboard-interactive";
      }
      let error: string | null = null;
      for (let i = 0; i < 3; i++) {
        const [pw] = await ask(cb, { hop, ...secret(`Password for ${hop}`, "Password", error) });
        await wait(300);
        if (pw === "demo") return p.logins[0] ?? "password";
        error = "The server refused this password.";
      }
      throw fail("password: refused");
    },
    trust: async (addr: string, burner: boolean) => void (burner ? burnerTrusted : trusted).add(addr),
    async answer(id: number, a: { values: string[]; save: boolean } | null) {
      waiting.get(id)?.(a);
      waiting.delete(id);
    },
  };
})();

/** A serial port the system offers (serial.rs `PortInfo`). */
export type PortInfo = { name: string; description: string };
export const serialPorts = () => (inTauri ? invoke<PortInfo[]>("serial_ports") : Promise.resolve<PortInfo[]>([{ name: "/dev/ttyUSB0", description: "USB serial (FTDI FT232R)" }, { name: "/dev/ttyACM0", description: "USB serial" }]));

export const profilesList = () => (inTauri ? invoke<Profile[]>("profiles_list") : demoProfiles.list());
export const profileSave = (profile: Profile) => (inTauri ? invoke<void>("profile_save", { profile }) : demoProfiles.save(profile));
export const recentProfiles = () => (inTauri ? invoke<string[]>("recent_profiles") : demoProfiles.recent());
/** "Don't ask again" on the plaintext warning, for the protocol and address it showed. */
export const profileSetPlainOk = (p: Profile) =>
  inTauri ? invoke<void>("profile_set_plain_ok", { id: p.id, protocol: p.protocol ?? "ssh", host: p.host, port: p.port }) : demoProfiles.save({ ...p, plain_ok: true });
export const profileDelete = (id: string) => (inTauri ? invoke<void>("profile_delete", { id }) : demoProfiles.remove(id));
/** Several at once, all or none (bulk edit, M6-08). */
export const profilesSave = (profiles: Profile[]) => (inTauri ? invoke<void>("profiles_save", { profiles }) : demoProfiles.saveMany(profiles));
export const loginsList = () => (inTauri ? invoke<SharedLogin[]>("logins_list") : demoProfiles.logins());
/** Replaces the Logins; the backend copies each into the Profiles that use it. */
export const loginsSave = (logins: SharedLogin[]) => (inTauri ? invoke<void>("logins_save", { logins }) : demoProfiles.saveLogins(logins));

// shortcut: browser-preview Profiles, in memory; `?profiles=500` seeds many for the filter check.
const demoProfiles = (() => {
  const count = Number(new URLSearchParams(globalThis.location?.search).get("profiles") ?? 0);
  const mk = (i: number, name: string, folder: string, tags: string[], color: string | null = null): Profile => ({
    id: `demo-${i}`, name, protocol: "ssh", host: `${name}.example.net`, port: 22, user: "deploy", logins: ["password"], key: null, jump: null, folder, tags, color,
  });
  let all: Profile[] = count
    ? Array.from({ length: count }, (_, i) => mk(i, `host-${i}`, `folder-${i % 40}`, [`t${i % 7}`]))
    : [
        mk(1, "prod-web-1", "Production", ["web"], "#e06c75"),
        mk(2, "prod-db", "Production", ["db"], "#e06c75"),
        mk(3, "staging", "Staging", ["web"], "#e5c07b"),
        mk(4, "build-runner", "Staging", ["ci"]),
        mk(5, "nas", "", ["home"], "#56b6c2"),
        mk(6, "mfa-bastion", "Production", ["mfa"]),
        { ...mk(7, "app-internal", "Production", ["web"]), jump: "demo-6" },
        { ...mk(8, "core-switch", "", ["net"]), protocol: "telnet", port: 23, user: "", logins: [] },
        { ...mk(9, "media-share", "", ["home"]), protocol: "ftps-explicit", port: 21, user: "media" },
        { ...mk(10, "hidden-wiki", "Research", ["tor"]), host: "wikiv2kzpfyphpbuszpf3v5uk2zvtoyxwgaiu3bh7wg5qrb4ojxdbmad.onion", route: { kind: "tor" } },
        { ...mk(11, "lab-gateway", "Research", ["proxy"]), route: { kind: "socks5", host: "bad-proxy.lab", port: 1080, user: "", ownTor: false } },
        { ...mk(12, "metrics", "Production", ["db"]), forwards: [
          { kind: "local", listenPort: 5432, allInterfaces: false, targetHost: "localhost", targetPort: 5432 },
          { kind: "local", listenPort: 3000, allInterfaces: false, targetHost: "grafana", targetPort: 3000 },
          { kind: "dynamic", listenPort: 1080, allInterfaces: false, targetHost: "", targetPort: 0 },
        ] },
        { ...mk(13, "win-desk", "Office", ["windows"]), protocol: "rdp", port: 3389, user: "anna", logins: [], jump: "demo-6", desktop: { domain: "CORP", nla: true, clipboard: true, view_only: false } },
        { ...mk(14, "kiosk", "Office", ["vnc"]), protocol: "vnc", port: 5901, user: "", logins: [], desktop: { domain: "", nla: true, clipboard: false, view_only: false } },
      ];
  const unlocked = async () => {
    if (!(await demoVault.status()).unlocked) throw new Error("Unlock the Vault first");
  };
  let history: string[] = [];
  let logins: SharedLogin[] = [];
  return {
    list: async () => (await unlocked(), structuredClone(all)),
    save: async (p: Profile) => {
      await unlocked();
      all = all.some((x) => x.id === p.id) ? all.map((x) => (x.id === p.id ? p : x)) : [...all, p];
    },
    remove: async (id: string) => {
      await unlocked();
      all = all.filter((x) => x.id !== id).map((x) => (x.jump === id ? { ...x, jump: null } : x));
    },
    recent: async () => (await unlocked(), history.filter((h) => all.some((p) => p.id === h))),
    remember: (id: string) => void (history = [id, ...history.filter((h) => h !== id)].slice(0, 50)),
    forgetKey: (id: string) => void (all = all.map((x) => (x.key === id ? { ...x, key: null } : x))),
    saveMany: async (ps: Profile[]) => {
      await unlocked();
      const login = (p: Profile) => logins.find((l) => l.id === p.login_id);
      for (const p of ps) {
        const l = login(p);
        const q = l ? { ...p, user: l.user, logins: l.logins, key: l.key } : p;
        all = all.some((x) => x.id === q.id) ? all.map((x) => (x.id === q.id ? q : x)) : [...all, q];
      }
    },
    logins: async () => (await unlocked(), structuredClone(logins)),
    saveLogins: async (next: SharedLogin[]) => {
      await unlocked();
      logins = structuredClone(next);
      all = all.map((p) => {
        if (!p.login_id) return p;
        const l = logins.find((x) => x.id === p.login_id);
        return l ? { ...p, user: l.user, logins: l.logins, key: l.key } : { ...p, login_id: null };
      });
    },
  };
})();

/** A private key known to the Vault (keys.rs `KeyEntry`). `path` set means it is read from disk. */
export type KeyEntry = { id: string; name: string; kind: string; public: string; fingerprint: string; encrypted: boolean; path: string | null };

export const keysList = () => (inTauri ? invoke<KeyEntry[]>("keys_list") : demoKeys.list());
export const keyImport = (name: string, text: string) => (inTauri ? invoke<KeyEntry>("key_import", { name, text }) : demoKeys.add(name, null));
export const keyAddFile = (name: string, path: string) => (inTauri ? invoke<KeyEntry>("key_add_file", { name, path }) : demoKeys.add(name, path));
export const keyGenerate = (name: string) => (inTauri ? invoke<KeyEntry>("key_generate", { name }) : demoKeys.add(name, null));
export const keyDelete = (id: string) => (inTauri ? invoke<void>("key_delete", { id }) : demoKeys.remove(id));

// shortcut: browser-preview keys, in memory, with made-up fingerprints; no key text is kept.
const demoKeys = (() => {
  let all: KeyEntry[] = [];
  const b64 = (n: number) => btoa(String.fromCharCode(...crypto.getRandomValues(new Uint8Array(n)))).replace(/=+$/, "");
  return {
    list: async () => structuredClone(all),
    async add(name: string, path: string | null) {
      const k: KeyEntry = { id: crypto.randomUUID(), name: name.trim(), kind: "ssh-ed25519", public: `ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI${b64(32)} ${name.trim()}`, fingerprint: `SHA256:${b64(32)}`, encrypted: false, path };
      all = [...all, k];
      return k;
    },
    async remove(id: string) {
      all = all.filter((k) => k.id !== id);
      demoProfiles.forgetKey(id);
    },
  };
})();

// shortcut: browser-preview Vault, in memory only, with a fake Argon2 delay; never stores anything.
const demoVault = (() => {
  let password: string | null = null;
  let unlocked = false;
  const slow = <T,>(f: () => T) => new Promise<T>((res, rej) => setTimeout(() => { try { res(f()); } catch (e) { rej(e); } }, 450));
  return {
    status: () => Promise.resolve<VaultStatus>({ exists: password !== null, unlocked, keychain: false }),
    create: (p: string) => slow(() => { if (p.length < 8) throw new Error("Use at least 8 characters"); password = p; unlocked = true; }),
    unlock: (p: string) => slow(() => { if (p !== password) throw new Error("wrong password, or the Vault file is damaged"); unlocked = true; }),
    lock: () => { unlocked = false; return Promise.resolve(); },
    change: (c: string, n: string) => slow(() => { if (c !== password) throw new Error("wrong password, or the Vault file is damaged"); password = n; }),
  };
})();

// shortcut: the demo backend only echoes; it exists for browser-based design review, not as a shell.
const demo = (() => {
  const sinks = new Map<number, (e: SessionEvent) => void>();
  let next = 0;
  const enc = new TextEncoder();
  const send = (id: number, s: string) => sinks.get(id)?.({ kind: "data", bytes: enc.encode(s) });
  const prompt = "\x1b]7;file://demo/home/you/terminax\x07\x1b]133;A\x07\x1b[38;5;244m~/terminax\x1b[0m \x1b[33mmain\x1b[0m\r\n\x1b[32m❯\x1b[0m \x1b]133;B\x07";
  return {
    open(onEvent: (e: SessionEvent) => void) {
      const id = ++next;
      sinks.set(id, onEvent);
      setTimeout(() => {
        send(id, "Browser preview: no shell runs here. Start the desktop app for a real Session.\r\n\r\n" + prompt);
      }, 30);
      return Promise.resolve(id);
    },
    write(id: number, bytes: Uint8Array) {
      const s = new TextDecoder().decode(bytes);
      send(id, s.replace(/\r/g, "\r\n" + "\x1b]133;C\x07\x1b]133;D;0\x07" + prompt));
      return Promise.resolve();
    },
  };
})();
