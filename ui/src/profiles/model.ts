// Profile model: the same rules as terminax-core's profile.rs, shown inline before saving.

import type { FollowShell } from "@/files/model";

export type Login = "password" | "key" | "agent" | "keyboard-interactive" | "anonymous";

export type Protocol = "ssh" | "telnet" | "ftp" | "ftps-explicit" | "ftps-implicit";

/** Label, default port and short tag shown beside non-SSH Profiles. */
export const PROTOCOLS: [Protocol, string, number, string][] = [
  ["ssh", "SSH", 22, "ssh"],
  ["telnet", "Telnet", 23, "telnet"],
  ["ftp", "FTP", 21, "ftp"],
  ["ftps-explicit", "FTPS (explicit, AUTH TLS)", 21, "ftps"],
  ["ftps-implicit", "FTPS (implicit TLS)", 990, "ftps"],
];
const info = (p: Protocol) => PROTOCOLS.find(([x]) => x === p)!;
export const protocolTag = (p: Protocol) => info(p)[3];
export const isFtp = (p: Protocol) => p.startsWith("ftp");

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
};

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
  const was = String(info(f.protocol ?? "ssh")[2]);
  const port = f.port.trim() === was || f.port.trim() === "" ? String(info(protocol)[2]) : f.port;
  if (protocol === "ssh") return { ...f, protocol, port, logins: f.logins.filter((l) => l !== "anonymous").length ? f.logins.filter((l) => l !== "anonymous") : ["password"] };
  const logins: Login[] = protocol === "telnet" ? [] : f.logins.includes("anonymous") ? ["anonymous"] : ["password"];
  return { ...f, protocol, port, logins, key: null, jump: null, follow: null, plain_ok: false };
}

/** What the dialog edits: the port and tags as typed. */
export type ProfileForm = Omit<Profile, "port" | "tags"> & { port: string; tags: string };

export type FormErrors = Partial<Record<"name" | "host" | "port" | "user" | "folder" | "tags" | "logins" | "key", string>>;

const control = /\p{Cc}/u;

export function validate(f: ProfileForm): FormErrors {
  const e: FormErrors = {};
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
  if (f.protocol === "ssh") {
    if (f.logins.length === 0 || f.logins.includes("anonymous")) e.logins = "Choose at least one way to log in.";
    else if (f.logins.includes("key") && !f.key) e.key = "Choose the key to log in with.";
  } else if (isFtp(f.protocol)) {
    if (!(f.logins.length === 1 && (f.logins[0] === "password" || f.logins[0] === "anonymous"))) e.logins = "Log in with a password or anonymously.";
    else if (f.logins[0] === "password" && !f.user.trim() && !e.user) e.user = "Enter the user name to log in with.";
  }
  if (tags.length > 32 || tags.some((t) => [...t].length > 32 || control.test(t))) e.tags = "Up to 32 tags, each under 32 characters.";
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
  const host = f.host.trim();
  return {
    ...f,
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
