// Importing another tool's sessions (M4-06): the backend previews a plan and applies the
// entries picked here in one Vault edit. In the browser preview a demo plan stands in
// (`?import=200` for a large one).

import { invoke } from "@tauri-apps/api/core";
import { inTauri, profileSave } from "@/lib/ipc";
import type { Login, Profile, Protocol } from "./model";

export type Source = "putty-file" | "putty-registry" | "ssh-config" | "moba";

export type Planned = {
  name: string;
  folder: string;
  protocol: Protocol;
  host: string;
  port: number;
  user: string;
  logins: Login[];
  keyPath: string | null;
  /** Index of its Jump Host in the plan's profiles. */
  jump: number | null;
  /** The existing Profile it repeats. */
  duplicate: string | null;
  notes: string[];
};
export type Plan = { profiles: Planned[]; keys: string[]; skipped: { name: string; reason: string }[]; ignored: number; notes: string[] };
export type KeyFile = { path: string; found: boolean; putty: boolean; encrypted: boolean; problem: string | null };
export type Preview = { token: number; plan: Plan; keys: KeyFile[] };
export type KeyChoice = { path: string; keepFile: boolean; passphrase: string | null };
export type Summary = { created: number; skipped: number; keys: number; folders: string[] };

export const importPreview = (source: Source, path: string | null) => (inTauri ? invoke<Preview>("import_preview", { source, path }) : demo.preview(source));
export const importApply = (token: number, selected: number[], keys: KeyChoice[]) =>
  inTauri ? invoke<Summary>("import_apply", { token, selected, keys }) : demo.apply(selected, keys);

/** Everything that is not already saved. */
export const initialSelection = (plan: Plan) => withJumps(plan, new Set(plan.profiles.flatMap((p, i) => (p.duplicate ? [] : [i]))));

/** `selected` plus every Jump Host its entries go through, unless that one is already saved:
 * a Profile never loses its Jump Host (the backend refuses that too). */
export function withJumps(plan: Plan, selected: Set<number>): Set<number> {
  const out = new Set(selected);
  for (const i of selected) {
    let j = plan.profiles[i]?.jump ?? null;
    for (let hops = 0; j !== null && hops < 8 && !plan.profiles[j]?.duplicate; hops++) {
      out.add(j);
      j = plan.profiles[j]?.jump ?? null;
    }
  }
  return out;
}

/** `selected` without `gone` and without every entry that goes through one of them. */
export function withoutJumps(plan: Plan, selected: Set<number>, gone: number[]): Set<number> {
  const out = new Set(selected);
  const through = (i: number) => {
    let j = plan.profiles[i]?.jump ?? null;
    for (let hops = 0; j !== null && hops < 8; hops++) {
      if (gone.includes(j)) return true;
      j = plan.profiles[j]?.jump ?? null;
    }
    return false;
  };
  for (const i of selected) if (gone.includes(i) || through(i)) out.delete(i);
  return out;
}

/** Entries by folder, folders in name order, the top level last. */
export function byFolder(plan: Plan): { folder: string; items: number[] }[] {
  const map = new Map<string, number[]>();
  plan.profiles.forEach((p, i) => map.set(p.folder, [...(map.get(p.folder) ?? []), i]));
  return [...map]
    .sort(([a], [b]) => (a === "" ? 1 : b === "" ? -1 : a.localeCompare(b)))
    .map(([folder, items]) => ({ folder, items }));
}

/** Keys the selected entries use and that can be read. */
export const keysInUse = (plan: Plan, keys: KeyFile[], selected: Set<number>) =>
  keys.filter((k) => k.found && !k.problem && plan.profiles.some((p, i) => selected.has(i) && p.keyPath === k.path));

export const address = (p: Planned) => `${p.user ? `${p.user}@` : ""}${p.host}:${p.port}`;

export const isWindows = () => /Windows/.test(globalThis.navigator?.userAgent ?? "");

// shortcut: browser-preview plan, one of each kind of entry and skip, padded to `?import=N`.
const demo = (() => {
  let last: Plan | null = null;
  const mk = (name: string, folder: string, host: string, extra: Partial<Planned> = {}): Planned => ({
    name, folder, protocol: "ssh", host, port: 22, user: "ops", logins: ["agent", "password"], keyPath: null, jump: null, duplicate: null, notes: [], ...extra,
  });
  const plan = (source: Source): Plan => {
    const count = Number(new URLSearchParams(globalThis.location?.search).get("import") ?? 0);
    const base: Planned[] = [
      mk("bastion", "Production", "bastion.example.net", { keyPath: "/home/demo/.ssh/ops_ed25519", logins: ["key", "agent", "password"] }),
      mk("db-primary", "Production", "db1.internal", { jump: 0, user: "postgres", notes: ["Its ProxyJump goes through 2 hosts; only the first, bastion, is used"] }),
      mk("web 1", "Production", "web1.example.net", { keyPath: "C:\\Users\\ann\\keys\\web.ppk", logins: ["key", "password"], notes: ["Its SOCKS 5 proxy (socks.example.net:1080) is not imported: Terminax does not use proxies yet"] }),
      mk("prod-db", "Production", "prod-db.example.net", { user: "deploy", duplicate: "demo-2" }),
      mk("router", "Network", "192.168.1.1", { protocol: "telnet", port: 23, user: "", logins: [] }),
      mk("files", "", "ftp.example.net", { protocol: "ftp", port: 21, user: "", logins: ["anonymous"], notes: ["Imported as plain FTP: if the server uses FTPS, change the protocol"] }),
      mk("backup", "", "backup.example.net", { keyPath: "/home/demo/keys/backup.ppk", logins: ["key", "password"] }),
    ];
    const extra = Array.from({ length: Math.max(0, count - base.length) }, (_, i) => mk(`host-${String(i).padStart(3, "0")}`, `site-${i % 12}`, `h${i}.example.net`));
    return {
      profiles: [...base, ...extra],
      keys: ["/home/demo/.ssh/ops_ed25519", "C:\\Users\\ann\\keys\\web.ppk", "/home/demo/keys/backup.ppk"],
      skipped: [
        { name: "Default Settings", reason: "PuTTY's defaults for new sessions, not a server" },
        { name: "*.example.net", reason: "a pattern for many hosts, not one server" },
        { name: "desktop", reason: "RDP sessions are not supported" },
        { name: "console", reason: "PuTTY serial sessions are not supported" },
        { name: "web-alias", reason: "same server as “web 1”" },
        { name: "empty", reason: "no host name" },
        { name: "-oProxyCommand=x", reason: "the host is required and cannot contain spaces" },
      ],
      ignored: 4,
      notes: [source === "moba" ? "MobaXterm's saved passwords are encrypted with a secret of that computer and are not imported: you are asked for each one on first connect." : "ssh config holds no passwords: you are asked for each one on first connect.", "Match blocks are not imported."],
    };
  };
  return {
    async preview(source: Source): Promise<Preview> {
      last = plan(source);
      return {
        token: 1,
        plan: last,
        keys: [
          { path: last.keys[0]!, found: true, putty: false, encrypted: false, problem: null },
          { path: last.keys[1]!, found: false, putty: false, encrypted: false, problem: "Use the full path to the key file" },
          { path: last.keys[2]!, found: true, putty: true, encrypted: true, problem: null },
        ],
      };
    },
    async apply(selected: number[], keys: KeyChoice[]): Promise<Summary> {
      if (!last) throw new Error("This preview is out of date: choose the file again");
      if (keys.some((k) => k.path.endsWith(".ppk") && k.passphrase !== "123")) throw new Error("The passphrase for /home/demo/keys/backup.ppk is not right");
      const plan = last;
      const ids = new Map(selected.map((i) => [i, `imp-${Date.now()}-${i}`]));
      for (const i of selected) {
        const p = plan.profiles[i]!;
        const jump = p.jump === null ? null : (ids.get(p.jump) ?? plan.profiles[p.jump]?.duplicate ?? null);
        const profile: Profile = { id: ids.get(i)!, name: p.name, protocol: p.protocol, host: p.host, port: p.port, user: p.user, logins: p.logins.filter((l) => l !== "key"), key: null, jump, folder: p.folder, tags: [], color: null };
        if (profile.protocol === "ssh" && !profile.logins.length) profile.logins = ["password"];
        await profileSave(profile);
      }
      last = null;
      return { created: selected.length, skipped: plan.profiles.length - selected.length + plan.skipped.length, keys: keys.length, folders: [...new Set(selected.map((i) => plan.profiles[i]!.folder).filter(Boolean))] };
    },
  };
})();
