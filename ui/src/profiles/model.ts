// Profile model: the same rules as terminax-core's profile.rs, shown inline before saving.

import type { FollowShell } from "@/files/model";

export type Login = "password" | "key" | "agent" | "keyboard-interactive" | "anonymous";

export type Protocol = "ssh" | "telnet" | "ftp" | "ftps-explicit" | "ftps-implicit" | "serial" | "rdp" | "vnc";

/** Label, default port and short tag shown beside non-SSH Profiles. */
export const PROTOCOLS: [Protocol, string, number, string][] = [
  ["ssh", "SSH", 22, "ssh"],
  ["telnet", "Telnet", 23, "telnet"],
  ["ftp", "FTP", 21, "ftp"],
  ["ftps-explicit", "FTPS (explicit, AUTH TLS)", 21, "ftps"],
  ["ftps-implicit", "FTPS (implicit TLS)", 990, "ftps"],
  ["serial", "Serial", 0, "serial"],
  ["rdp", "RDP (Windows desktop)", 3389, "rdp"],
  ["vnc", "VNC (remote desktop)", 5900, "vnc"],
];
const info = (p: Protocol) => PROTOCOLS.find(([x]) => x === p)!;
export const protocolTag = (p: Protocol) => info(p)[3];
/** Where a Profile connects, as one line: `ftp://ann@host:21`, or a serial line's settings. */
export const address = (p: Pick<Profile, "protocol" | "user" | "host" | "port" | "serial">) =>
  p.serial ? `serial://${serialSummary(p.serial)}` : `${p.protocol && p.protocol !== "ssh" ? `${protocolTag(p.protocol)}://` : ""}${p.user ? `${p.user}@` : ""}${p.host}:${p.port}`;
export const isFtp = (p: Protocol) => p.startsWith("ftp");
/** Shown on a canvas instead of a terminal (M7-05, M7-07). */
export const isDesktop = (p: Protocol) => p === "rdp" || p === "vnc";
/** FTP and desktop Panes have no terminal to type into. */
/** Sent in the clear: the Pane warns before connecting (Telnet, plain FTP, VNC). */
export const isPlain = (p: Protocol) => p === "telnet" || p === "ftp" || p === "vnc";
/** Encrypted with TLS, the certificate pinned like a host key (ADR 0010). */
export const isTls = (p: Protocol) => p.startsWith("ftps") || p === "rdp";
export const noTerminal = (p: Protocol) => isFtp(p) || isDesktop(p);

export type Profile = {
  id: string;
  name: string;
  /** Older Profiles have none: SSH. */
  protocol: Protocol;
  host: string;
  port: number;
  user: string;
  /** Tried in this order; the first that works wins. */
  logins: Login[];
  /** Vault key id, for the "key" login. */
  key: string | null;
  jump: string | null;
  folder: string;
  tags: string[];
  color: string | null;
  /** Type the folder-following line for this shell after each login (files/model.ts). */
  follow?: FollowShell | null;
  /** Not warned again that the protocol is unencrypted (Telnet, plain FTP). */
  plain_ok?: boolean;
  /** Server Stats for this Profile; absent or null follows the setting. */
  stats?: boolean | null;
  /** How the Session reaches the host (ADR 0013); absent is direct. */
  route?: Route;
  /** SSH forwards started after each login (ADR 0017). */
  forwards?: Forward[];
  /** Log each Session made from it (ADR 0018); never a Burner one. */
  log?: LogSpec | null;
  /** The shared Login whose user, login methods and key it uses (M6-08); the backend copies
   * them into these fields whenever either is saved. */
  login_id?: string | null;
  /** A Serial Profile's line (M7-02); its `host` mirrors the port name. */
  serial?: SerialSpec | null;
  /** X11 forwarding (M7-03); null is off. */
  x11?: { trusted: boolean } | null;
  /** RDP and VNC settings (M7-04, M7-06). */
  desktop?: DesktopSpec | null;
};

export type DesktopSpec = {
  /** RDP: the Windows domain; empty for none. */
  domain: string;
  /** RDP: Network Level Authentication, the password checked before the server draws. */
  nla: boolean;
  /** Clipboard text shared with the desktop; never for a Burner Session. */
  clipboard: boolean;
  /** VNC: watch only. */
  view_only: boolean;
};
/** As desktop_cmd.rs reads a Profile without settings: RDP shares the clipboard over its TLS; VNC,
 * unencrypted, only when turned on. */
export const defaultDesktop = (p: Protocol): DesktopSpec => ({ domain: "", nla: true, clipboard: p === "rdp", view_only: false });

export type SerialSpec = {
  port: string;
  baud: number;
  data_bits: number;
  parity: "none" | "odd" | "even";
  stop_bits: number;
  flow: "none" | "rts-cts" | "xon-xoff";
  enter: "cr" | "lf" | "cr-lf";
};
export const defaultSerial = (port = ""): SerialSpec => ({ port, baud: 115200, data_bits: 8, parity: "none", stop_bits: 1, flow: "none", enter: "cr" });
export const BAUDS = [300, 1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600];
/** `/dev/ttyUSB0 115200 8N1`, as the status bar shows a serial line. */
export const serialSummary = (s: SerialSpec) => `${s.port} ${s.baud} ${s.data_bits}${s.parity[0]!.toUpperCase()}${s.stop_bits}`;

/** A device, never a file or network path (serial.rs `port_ok`). */
export function serialPortOk(port: string): boolean {
  if (port.length > 256 || /\p{Cc}/u.test(port)) return false;
  if (port.startsWith("/dev/")) return !port.includes("\\") && port.slice(5).split("/").every((c) => c !== "" && c !== "." && c !== "..");
  return /^(\\\\\.\\)?com[1-9]\d{0,2}$/i.test(port);
}

/** Why a serial line's settings cannot be saved, or null. */
export function serialError(s: SerialSpec | null | undefined): string | null {
  if (!s || !s.port.trim()) return "Choose the serial port.";
  if (!serialPortOk(s.port.trim())) return "Use a device under /dev/, or COM1 to COM999.";
  if (!Number.isInteger(s.baud) || s.baud < 50 || s.baud > 12_000_000) return "The baud rate must be between 50 and 12000000.";
  return null;
}

/** A Login (M6-08): a user, login methods and key several SSH Profiles share. */
export type SharedLogin = { id: string; name: string; user: string; logins: Login[]; key: string | null };

/** The fields bulk edit changes (M6-08). */
export type BulkField = "folder" | "tags" | "color" | "login_id" | "route" | "stats";
export const MIXED = Symbol("mixed");

/** The value every Profile has for `k`, or MIXED. */
export function shared<K extends BulkField>(list: Profile[], k: K): Profile[K] | typeof MIXED {
  const norm = (p: Profile) => JSON.stringify(k === "tags" ? [...p.tags].sort() : (p[k] ?? null));
  const first = list[0];
  if (!first) return MIXED;
  return list.every((p) => norm(p) === norm(first)) ? (first[k] ?? null) as Profile[K] : MIXED;
}

/** Each Profile with only the edited fields changed. A Login goes only to SSH Profiles, Tor
 * only where it is offered (not FTP); a Profile leaving its Login keeps the fields it had. */
export function bulkApply(list: Profile[], patch: Partial<Pick<Profile, BulkField>>, logins: SharedLogin[] = []): Profile[] {
  return list.map((p) => {
    const next: Profile = { ...p };
    if ("folder" in patch) next.folder = (patch.folder ?? "").trim();
    if ("tags" in patch) next.tags = patch.tags ?? [];
    if ("color" in patch) next.color = patch.color ?? null;
    if ("stats" in patch && !isFtp(p.protocol ?? "ssh")) next.stats = patch.stats ?? null;
    if ("route" in patch && !(patch.route?.kind === "tor" && isFtp(p.protocol ?? "ssh"))) next.route = patch.route;
    if ("login_id" in patch && (p.protocol ?? "ssh") === "ssh") {
      const l = logins.find((x) => x.id === patch.login_id);
      next.login_id = l ? l.id : null;
      if (l) Object.assign(next, { user: l.user, logins: l.logins, key: l.key });
    }
    return next;
  });
}

/** Logins for imported SSH Profiles: one per user, login methods and key that two or more of
 * them share, named after the user. Returns the Logins and the Profiles using them. */
export function groupLogins(list: Profile[], have: SharedLogin[] = []): { logins: SharedLogin[]; profiles: Profile[] } {
  const groups = new Map<string, Profile[]>();
  for (const p of list) {
    if ((p.protocol ?? "ssh") !== "ssh" || !p.user || p.login_id) continue;
    const k = JSON.stringify([p.user, p.logins, p.key]);
    groups.set(k, [...(groups.get(k) ?? []), p]);
  }
  const logins: SharedLogin[] = [];
  const using = new Map<string, string>();
  for (const [k, ps] of groups) {
    if (ps.length < 2) continue;
    const [user, methods, key] = JSON.parse(k) as [string, Login[], string | null];
    const same = have.find((l) => JSON.stringify([l.user, l.logins, l.key]) === k);
    const l = same ?? { id: newId(), name: user, user, logins: methods, key };
    if (!same) logins.push(l);
    for (const p of ps) using.set(p.id, l.id);
  }
  return { logins, profiles: list.map((p) => (using.has(p.id) ? { ...p, login_id: using.get(p.id)! } : p)) };
}

export type LogSpec = { folder: string; raw: boolean; stamps: boolean };

/** profile.rs `Route`. `ownTor` marks the "My own Tor service" preset of SOCKS5. */
export type Route = { kind: "direct" } | { kind: "tor" } | { kind: "socks5"; host: string; port: number; user: string; ownTor: boolean };
export type RouteChoice = "direct" | "socks5" | "tor" | "own-tor";
export const ROUTES: [RouteChoice, string, string][] = [
  ["direct", "Direct", "Connects straight to the host."],
  ["socks5", "SOCKS5 proxy", "The proxy sees which host you connect to; it cannot read an SSH or TLS Session. Its password, if any, goes to the proxy unencrypted."],
  ["tor", "Tor (built in)", "Through the Tor network: the host does not see your address, and the first relay does not see the host. Starting Tor the first time takes a while."],
  ["own-tor", "My own Tor service", "Through the Tor service already running on this computer, at 127.0.0.1:9050."],
];
export const OWN_TOR: Route = { kind: "socks5", host: "127.0.0.1", port: 9050, user: "", ownTor: true };
export const routeChoice = (r: Route | undefined): RouteChoice => (!r || r.kind === "direct" ? "direct" : r.kind === "tor" ? "tor" : r.ownTor ? "own-tor" : "socks5");
/** A short label for the status bar and sidebar; null when direct. */
export function routeLabel(r: Route | undefined): string | null {
  if (!r || r.kind === "direct") return null;
  if (r.kind === "tor") return "via Tor";
  return r.ownTor ? "via own Tor" : `via ${r.host}:${r.port}`;
}
/** The route a Session takes (ADR 0013): Tor when asked once, else the destination's, or if
 * that is direct, its outermost Jump Host's own, as the backend does. */
export function sessionRoute(p: Profile, all: Profile[] | null, torOnce = false): Route {
  if (torOnce) return { kind: "tor" };
  if (p.route && p.route.kind !== "direct") return p.route;
  let outer = p;
  const seen = new Set([p.id]);
  for (let j = all?.find((x) => x.id === outer.jump); j && !seen.has(j.id); j = all?.find((x) => x.id === outer.jump)) {
    seen.add(j.id);
    outer = j;
  }
  return outer.route ?? { kind: "direct" };
}

/** A quick connect's `user@host:port` (IPv6 in brackets) as a Profile of its own, or what is
 * wrong with it. Only SSH and Telnet: a Burner quick connect opens a terminal. */
export function parseQuick(text: string, protocol: "ssh" | "telnet"): Profile | string {
  const m = /^(?:([^@\s]+)@)?(\[[0-9a-fA-F:.]+\]|[^:@\s\[\]]+)(?::(\d+))?$/.exec(text.trim());
  if (!m) return "Type user@host, or user@host:port.";
  const host = m[2]!.replace(/^\[|\]$/g, "");
  const port = m[3] ? Number(m[3]) : protocol === "ssh" ? 22 : 23;
  const p: Profile = { id: "quick", name: host, protocol, host, port, user: m[1] ?? "", logins: protocol === "ssh" ? ["agent", "password", "keyboard-interactive"] : [], key: null, jump: null, folder: "", tags: [], color: null };
  const e = validate(toForm(p));
  const first = e.host ?? e.port ?? e.user ?? e.route;
  return first ? first : p;
}

export const isOnion = (host: string) => host.toLowerCase().replace(/\.+$/, "").endsWith(".onion");

export type ForwardKind = "local" | "remote" | "dynamic";
/** profile.rs `Forward`. */
export type Forward = { kind: ForwardKind; listenPort: number; allInterfaces: boolean; targetHost: string; targetPort: number };
export const FORWARD_KINDS: [ForwardKind, string, string][] = [
  ["local", "Local (-L)", "A port on this computer reaches a host beyond the server."],
  ["remote", "Remote (-R)", "A port on the server reaches a host on this side."],
  ["dynamic", "Dynamic (-D)", "A SOCKS5 port on this computer; the server makes each connection."],
];
export const MAX_FORWARDS = 32;

const portOk = (n: number) => Number.isInteger(n) && n >= 1 && n <= 65535;
const hostOk = (h: string) => !!h.trim() && !/\s/.test(h.trim()) && !control.test(h) && !h.trim().startsWith("-") && h.trim().length <= 253;

/** The same rules as `Forward::validate`; null when it is fine. */
export function forwardError(f: Forward): string | null {
  if (!portOk(f.listenPort)) return "The listening port must be 1 to 65535.";
  if (f.kind === "dynamic") return null;
  if (!hostOk(f.targetHost)) return "Enter the host its connections go to.";
  if (!portOk(f.targetPort)) return "The target port must be 1 to 65535.";
  return null;
}

/** A one-line summary, as `ssh` writes it. */
export function forwardText(f: Forward): string {
  const bind = f.allInterfaces ? "*:" : "";
  if (f.kind === "dynamic") return `-D ${bind}${f.listenPort}`;
  return `-${f.kind === "local" ? "L" : "R"} ${bind}${f.listenPort}:${f.targetHost}:${f.targetPort}`;
}

/** SSH's login methods, in the dialog's order. */
export const LOGINS: [Login, string][] = [
  ["password", "Password"],
  ["key", "Private key"],
  ["agent", "SSH agent"],
  ["keyboard-interactive", "Keyboard-interactive"],
];

/**
 * Switch the form to `protocol`: the port follows when it was the old default, and only what
 * the protocol uses stays (logins, key, Jump Host, folder following are SSH's).
 */
export function withProtocol(f: ProfileForm, protocol: Protocol): ProfileForm {
  if (protocol === "serial") {
    const serial = f.serial ?? defaultSerial();
    return { ...f, protocol, host: serial.port, port: "0", user: "", logins: [], key: null, jump: null, follow: null, plain_ok: false, route: { kind: "direct" }, forwards: [], login_id: null, stats: null, x11: null, serial };
  }
  if (f.protocol === "serial") f = { ...f, serial: null, host: "", port: "" };
  if (isDesktop(protocol)) {
    const was = String(info(f.protocol ?? "ssh")[2]);
    const port = f.port.trim() === was || f.port.trim() === "" ? String(info(protocol)[2]) : f.port;
    const d = f.desktop ?? defaultDesktop(protocol);
    // VNC is not encrypted: its clipboard is shared only when the user turns it on.
    const desktop = protocol === "vnc" ? { ...d, domain: "", nla: true, clipboard: f.protocol === "vnc" && d.clipboard } : { ...d, view_only: false };
    return { ...f, protocol, port, user: protocol === "vnc" ? "" : f.user, logins: [], key: null, follow: null, plain_ok: false, forwards: [], login_id: null, stats: null, x11: null, log: null, desktop };
  }
  if (f.desktop) f = { ...f, desktop: null };
  const was = String(info(f.protocol ?? "ssh")[2]);
  const port = f.port.trim() === was || f.port.trim() === "" ? String(info(protocol)[2]) : f.port;
  if (protocol === "ssh") return { ...f, protocol, port, logins: f.logins.filter((l) => l !== "anonymous").length ? f.logins.filter((l) => l !== "anonymous") : ["password"] };
  const logins: Login[] = protocol === "telnet" ? [] : f.logins.includes("anonymous") ? ["anonymous"] : ["password"];
  const route = protocol.startsWith("ftp") && f.route?.kind === "tor" ? { kind: "direct" as const } : f.route;
  return { ...f, protocol, port, logins, key: null, jump: null, follow: null, plain_ok: false, route, forwards: [], login_id: null, x11: null, log: protocol.startsWith("ftp") ? null : f.log };
}

/** What the dialog edits: the port and tags as typed. */
export type ProfileForm = Omit<Profile, "port" | "tags"> & { port: string; tags: string };

export type FormErrors = Partial<Record<"name" | "host" | "port" | "user" | "folder" | "tags" | "logins" | "key" | "route" | "proxyHost" | "proxyPort" | "proxyUser" | "forwards" | "log" | "serial" | "domain", string>>;

const control = /\p{Cc}/u;

export function validate(f: ProfileForm): FormErrors {
  const e: FormErrors = {};
  if (f.protocol === "serial") {
    const why = serialError(f.serial);
    if (why) e.serial = why;
    if ([...(f.name.trim() || f.serial?.port || "")].length > 100) e.name = "Keep the name under 100 characters.";
    if ([...f.folder.trim()].length > 100 || control.test(f.folder)) e.folder = "Keep the folder name under 100 characters.";
    const tags = parseTags(f.tags);
    if (tags.length > 32 || tags.some((t) => [...t].length > 32 || control.test(t))) e.tags = "Up to 32 tags, each under 32 characters.";
    return e;
  }
  const host = f.host.trim();
  if (!host) e.host = "Enter a host name or address.";
  else if (/\s/.test(host) || control.test(host)) e.host = "A host cannot contain spaces.";
  else if (host.startsWith("-")) e.host = "A host cannot start with a dash.";
  else if (host.length > 253) e.host = "That host name is too long.";
  const port = f.port.trim();
  if (!/^\d+$/.test(port) || Number(port) < 1 || Number(port) > 65535) e.port = "1 to 65535.";
  if (/\s/.test(f.user.trim()) || control.test(f.user) || f.user.trim().startsWith("-")) e.user = "A user name cannot contain spaces.";
  else if (f.user.trim().length > 64) e.user = "That user name is too long.";
  if ([...(f.name.trim() || host)].length > 100) e.name = "Keep the name under 100 characters.";
  if (control.test(f.name)) e.name = "The name contains an invisible control character.";
  if ([...f.folder.trim()].length > 100 || control.test(f.folder)) e.folder = "Keep the folder name under 100 characters.";
  const tags = parseTags(f.tags);
  if (isDesktop(f.protocol)) {
    if (f.protocol === "vnc" && f.user.trim()) e.user = "VNC has no user name.";
    const d = f.desktop?.domain ?? "";
    if (/\s/.test(d) || control.test(d) || d.length > 255) e.domain = "A domain cannot contain spaces.";
  }
  if (f.protocol === "ssh") {
    if (f.logins.length === 0 || f.logins.includes("anonymous")) e.logins = "Choose at least one way to log in.";
    else if (f.logins.includes("key") && !f.key) e.key = "Choose the key to log in with.";
  } else if (isFtp(f.protocol)) {
    if (!(f.logins.length === 1 && (f.logins[0] === "password" || f.logins[0] === "anonymous"))) e.logins = "Log in with a password or anonymously.";
    else if (f.logins[0] === "password" && !f.user.trim() && !e.user) e.user = "Enter the user name to log in with.";
  }
  if (tags.length > 32 || tags.some((t) => [...t].length > 32 || control.test(t))) e.tags = "Up to 32 tags, each under 32 characters.";
  const r = f.route ?? { kind: "direct" };
  if (r.kind === "direct" && !e.host && isOnion(host)) e.route = "An onion address can only be reached through Tor.";
  else if (r.kind === "tor" && isFtp(f.protocol)) e.route = "FTP cannot use the built-in Tor client; choose “My own Tor service”.";
  else if (r.kind === "socks5") {
    if (!hostOk(r.host)) e.proxyHost = "Enter the proxy's host name or address.";
    if (!portOk(r.port)) e.proxyPort = "1 to 65535.";
    if (/\s/.test(r.user) || control.test(r.user) || r.user.length > 64) e.proxyUser = "A user name cannot contain spaces.";
  }
  if (f.log && !/^(\/|[A-Za-z]:[\\/]|\\\\)/.test(f.log.folder.trim())) e.log = "Choose the folder logs go in.";
  const fw = f.forwards ?? [];
  if (fw.length && f.protocol !== "ssh") e.forwards = "Only SSH Profiles can forward ports.";
  else if (fw.length > MAX_FORWARDS) e.forwards = `Up to ${MAX_FORWARDS} forwards.`;
  else if (fw.some((x) => forwardError(x))) e.forwards = "Fix the forwards marked below.";
  return e;
}

/** Every method once: the chosen ones first, in the order they are tried, then the rest. */
export const loginRows = (chosen: Login[]): { login: Login; on: boolean }[] => [
  ...chosen.map((login) => ({ login, on: true })),
  ...LOGINS.filter(([l]) => !chosen.includes(l)).map(([login]) => ({ login, on: false })),
];

/** Turn a method on (it is tried last) or off. */
export const toggleLogin = (chosen: Login[], l: Login): Login[] => (chosen.includes(l) ? chosen.filter((x) => x !== l) : [...chosen, l]);

/** Move a chosen method one place earlier (-1) or later (+1). */
export function moveLogin(chosen: Login[], l: Login, by: -1 | 1): Login[] {
  const i = chosen.indexOf(l);
  const j = i + by;
  if (i < 0 || j < 0 || j >= chosen.length) return chosen;
  const next = [...chosen];
  next[i] = chosen[j]!;
  next[j] = l;
  return next;
}

/** SSH Profiles `id` may use as its Jump Host: not itself, nor any whose own chain reaches it. */
export function jumpCandidates(all: Profile[], id: string): Profile[] {
  const byId = new Map(all.map((p) => [p.id, p]));
  const reaches = (p: Profile) => {
    const seen = new Set<string>();
    for (let at: Profile | undefined = p; at && !seen.has(at.id); at = at.jump ? byId.get(at.jump) : undefined) {
      if (at.id === id) return true;
      seen.add(at.id);
    }
    return false;
  };
  return all.filter((p) => (p.protocol ?? "ssh") === "ssh" && !reaches(p));
}

export const parseTags = (s: string) => [...new Set(s.split(",").map((t) => t.trim()).filter(Boolean))];

export function toForm(p: Profile): ProfileForm {
  return { ...p, protocol: p.protocol ?? "ssh", port: String(p.port), tags: p.tags.join(", ") };
}

/** Call only once `validate` returned no errors. The name falls back to the host. */
export function fromForm(f: ProfileForm): Profile {
  const serial = f.protocol === "serial" && f.serial ? { ...f.serial, port: f.serial.port.trim() } : null;
  const host = serial ? serial.port : f.host.trim();
  return {
    ...f,
    serial,
    name: f.name.trim() || host,
    host,
    port: Number(f.port.trim()),
    user: f.user.trim(),
    folder: f.folder.trim(),
    tags: parseTags(f.tags),
  };
}

export const newId = () => crypto.randomUUID();

export function blank(folder = ""): ProfileForm {
  return { id: newId(), name: "", protocol: "ssh", host: "", port: "22", user: "", logins: ["password"], key: null, jump: null, folder, tags: "", color: null };
}

export function duplicate(p: Profile): Profile {
  return { ...p, id: newId(), name: `${p.name} copy` };
}

export function moveToFolder(p: Profile, folder: string): Profile {
  return { ...p, folder: folder.trim() };
}

export type Tree = { folders: { name: string; profiles: Profile[] }[]; loose: Profile[] };

const byName = (a: { name: string }, b: { name: string }) => a.name.localeCompare(b.name, undefined, { sensitivity: "base", numeric: true });

/**
 * Group into folders, keeping only Profiles that match every word of `query` (in the name, host,
 * user, folder or a tag) and, if given, carry `tag`. Folders left empty are dropped.
 */
export function buildTree(profiles: Profile[], query: string, tag: string | null): Tree {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const match = (p: Profile) => {
    if (tag && !p.tags.includes(tag)) return false;
    if (!words.length) return true;
    const hay = `${p.name}\n${p.host}\n${p.user}\n${p.folder}\n${p.tags.join("\n")}`.toLowerCase();
    return words.every((w) => hay.includes(w));
  };
  const folders = new Map<string, Profile[]>();
  const loose: Profile[] = [];
  for (const p of profiles) {
    if (!match(p)) continue;
    if (!p.folder) loose.push(p);
    else {
      const list = folders.get(p.folder);
      if (list) list.push(p);
      else folders.set(p.folder, [p]);
    }
  }
  return {
    folders: [...folders].map(([name, ps]) => ({ name, profiles: ps.sort(byName) })).sort(byName),
    loose: loose.sort(byName),
  };
}

export const allTags = (profiles: Profile[]) => [...new Set(profiles.flatMap((p) => p.tags))].sort((a, b) => a.localeCompare(b));
export const allFolders = (profiles: Profile[]) => [...new Set(profiles.map((p) => p.folder).filter(Boolean))].sort((a, b) => a.localeCompare(b));
