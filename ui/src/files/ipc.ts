// SFTP and Transfer Queue commands (src-tauri/src/sftp_cmd.rs, transfer_cmd.rs). Outside Tauri a
// demo file system and queue stand in, for design review and screenshots.

import { Channel, invoke } from "@tauri-apps/api/core";
import { open as pickNative } from "@tauri-apps/plugin-dialog";
import { inTauri, type OpenOpts, type SshPrompt, type TorProgress } from "@/lib/ipc";
import { joinPath, parentPath, type Entry } from "./model";

/** An open File Session. `noChmod`: why Permissions… cannot work, when the server said so. */
export type Opened = { id: number; home: string; noChmod?: string | null };

export type FsError = { kind: "permission-denied" | "not-found" | "exists" | "connection-lost" | "no-sftp" | "other"; path: string; message: string };
export const fsError = (e: unknown): FsError =>
  typeof e === "object" && e && "message" in e ? (e as FsError) : { kind: "other", path: "", message: String(e) };

export type Direction = "upload" | "download";
export type Resolve = "overwrite" | "skip" | "keep-both";
export type TransferState =
  | { kind: "queued" | "running" | "paused" | "waiting" | "done" | "cancelled" }
  | { kind: "conflict"; file: string }
  | { kind: "failed"; reason: string };
export type TransferView = {
  id: number;
  group: string;
  session: string;
  direction: Direction;
  name: string;
  state: TransferState;
  files: number;
  done: number;
  total: number;
  rate: number;
  eta: number | null;
  note: string | null;
};
export type TransferFile = { name: string; done: number; size: number; finished: boolean };
export type Kept = { profile: string | null; session: string; name: string; direction: Direction; done: number; total: number };
export type Batch = { changed: TransferView[]; removed: number[] };

/** Local files or folders to upload; empty when the user cancelled. */
export async function pickLocal(folders: boolean): Promise<string[]> {
  if (!inTauri) return ["/home/you/report.pdf"];
  const p = await pickNative({ multiple: true, directory: folders, title: folders ? "Upload folders" : "Upload files" });
  return p === null ? [] : Array.isArray(p) ? p : [p];
}

/** A local folder to download into, starting at `last`; null when cancelled. */
export async function pickDownloadFolder(last: string | null): Promise<string | null> {
  if (!inTauri) return "/home/demo/Downloads";
  const p = await pickNative({ directory: true, defaultPath: last ?? undefined, title: "Download to" });
  return typeof p === "string" ? p : null;
}

/** Log in to an FTP or FTPS Profile as the Pane showed it (a Profile changed since is refused);
 * password questions arrive on `onPrompt`. Once open it is used like an SFTP Session. */
export async function ftpOpen(
  p: { id: string; protocol: string; host: string; port: number },
  acceptPlain: boolean,
  onPrompt: (id: number, prompt: SshPrompt) => void,
  opts: OpenOpts = {},
  onTor?: (t: TorProgress) => void,
): Promise<Opened> {
  // The preview's FTP server says it has no SITE CHMOD, to show that state.
  if (!inTauri) return demoFs.open().then((o) => ({ ...o, noChmod: "This server does not let Terminax change permissions" }));
  const ch = new Channel<{ prompt: { id: number; prompt: SshPrompt } } | { tor: TorProgress }>();
  ch.onmessage = (m) => ("prompt" in m ? onPrompt(m.prompt.id, m.prompt.prompt) : onTor?.(m.tor));
  return invoke<Opened>("ftp_open", { profileId: p.id, protocol: p.protocol, host: p.host, port: p.port, acceptPlain, opts, onEvent: ch });
}

export const sftpOpen = (sessionId: number) => (inTauri ? invoke<Opened>("sftp_open", { sessionId }) : demoFs.open());
export const sftpClose = (id: number) => (inTauri ? invoke<void>("sftp_close", { id }) : Promise.resolve());

/** Entries arrive in batches through `onBatch`, the first at once; resolves when all are in. */
export function sftpList(id: number, path: string, onBatch: (b: Entry[]) => void): Promise<void> {
  if (!inTauri) return demoFs.list(path, onBatch);
  const ch = new Channel<Entry[]>();
  ch.onmessage = onBatch;
  return invoke<void>("sftp_list", { id, path, onBatch: ch });
}
export const sftpStat = (id: number, path: string) => (inTauri ? invoke<Entry>("sftp_stat", { id, path, follow: true }) : demoFs.stat(path));
export const sftpRename = (id: number, from: string, to: string) => (inTauri ? invoke<void>("sftp_rename", { id, from, to }) : demoFs.rename(from, to));
export const sftpMkdir = (id: number, path: string) => (inTauri ? invoke<void>("sftp_mkdir", { id, path }) : demoFs.mkdir(path));
export const sftpChmod = (id: number, path: string, mode: number) => (inTauri ? invoke<void>("sftp_chmod", { id, path, mode }) : demoFs.chmod(path, mode));
export const sftpRemove = (id: number, path: string, dir: boolean) => (inTauri ? invoke<void>("sftp_remove", { id, path, dir }) : demoFs.remove(path));
/** `null` when the folder holds over 10,000 entries. */
export const sftpCount = (id: number, path: string) => (inTauri ? invoke<number | null>("sftp_count", { id, path }) : demoFs.count(path));
/** Returns what could not be removed. */
export const sftpRemoveTree = (id: number, path: string) => (inTauri ? invoke<FsError[]>("sftp_remove_tree", { id, path }) : demoFs.removeTree(path));

export function transferSubscribe(onBatch: (b: Batch) => void): Promise<TransferView[]> {
  if (!inTauri) return demoQueue.subscribe(onBatch);
  const ch = new Channel<Batch>();
  ch.onmessage = onBatch;
  return invoke<TransferView[]>("transfer_subscribe", { onEvent: ch });
}
export const transferAttach = (pane: string, sftpId: number) => (inTauri ? invoke<void>("transfer_attach", { pane, sftpId }) : demoQueue.attach(pane));
export const transferSetLimit = (n: number) => (inTauri ? invoke<void>("transfer_set_limit", { n }) : Promise.resolve());
export const transferAdd = (r: { pane: string; session: string; profile: string | null; direction: Direction; remote: string; local: string }) =>
  inTauri ? invoke<number>("transfer_add", r) : demoQueue.add(r);
const act = (cmd: string, id: number) => (inTauri ? invoke<void>(cmd, { id }) : demoQueue.act(cmd, id));
export const transferPause = (id: number) => act("transfer_pause", id);
export const transferResume = (id: number) => act("transfer_resume", id);
export const transferRetry = (id: number) => act("transfer_retry", id);
export const transferCancel = (id: number) => act("transfer_cancel", id);
export const transferAnswer = (id: number, resolve: Resolve, all: boolean) => (inTauri ? invoke<void>("transfer_answer", { id, resolve, all }) : demoQueue.answer(id, resolve));
export const transferClear = () => (inTauri ? invoke<void>("transfer_clear") : demoQueue.clear());
export const transferItems = (id: number) => (inTauri ? invoke<TransferFile[]>("transfer_items", { id }) : demoQueue.items(id));
/** Pause everything and keep the unfinished in the Vault; returns how many. */
export const transfersKeep = () => (inTauri ? invoke<number>("transfers_keep") : Promise.resolve(0));
export const transfersKept = (sessionId: number) => (inTauri ? invoke<Kept[]>("transfers_kept", { sessionId }) : Promise.resolve<Kept[]>([]));
export const transfersRestore = (sessionId: number, pane: string) => (inTauri ? invoke<number>("transfers_restore", { sessionId, pane }) : Promise.resolve(0));
export const transfersForget = (sessionId: number) => (inTauri ? invoke<void>("transfers_forget", { sessionId }) : Promise.resolve());

// shortcut: browser-preview file system. /home/demo has a few files, /srv/many 50,000,
// /srv/odd hostile names, /root is permission denied. Nothing persists.
const demoFs = (() => {
  type Node = Entry & { children?: Map<string, Node> };
  const now = Math.floor(Date.now() / 1000);
  const dir = (name: string, mode = 0o755): Node => ({ name, kind: "dir", size: 4096, modified: now - 86400 * 3, mode, target: null, children: new Map() });
  const file = (name: string, size: number, mode = 0o644, age = 3600): Node => ({ name, kind: "file", size, modified: now - age, mode, target: null });
  const root = dir("/");
  const add = (parent: Node, n: Node) => (parent.children!.set(n.name, n), n);
  const home = add(add(root, dir("home")), dir("demo", 0o750));
  for (const [n, s, a] of [["notes.md", 2_340, 600], ["deploy.sh", 1_204, 7200], ["backup-2026-12.tar.gz", 3_822_118_912, 86400 * 9], [".bashrc", 3_771, 86400 * 60], [".profile", 807, 86400 * 60]] as const)
    add(home, file(n, s, n.endsWith(".sh") ? 0o755 : 0o644, a));
  const src = add(home, dir("src"));
  add(src, file("main.rs", 18_220));
  add(src, file("Cargo.toml", 611));
  add(home, dir(".ssh", 0o700));
  add(home, { ...file("current", 0, 0o777), kind: "link", target: "/srv/releases/2026-12-21" });
  const srv = add(root, dir("srv"));
  const many = add(srv, dir("many"));
  for (let i = 0; i < 50_000; i++) add(many, file(`f${String(i).padStart(5, "0")}`, (i * 7919) % 100_000, 0o644, i));
  const odd = add(srv, dir("odd"));
  for (const n of ["-rf", "name with spaces.txt", "line\nbreak.txt", "\u{10FF80}\u{10FFFF}latin1-bytes", "ünïcödé.txt", "<script>.html"]) add(odd, file(n, 12));
  add(root, dir("root", 0o700));
  add(add(root, dir("var")), dir("log"));
  add(root, dir("tmp", 0o1777));

  const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
  const err = (kind: FsError["kind"], path: string, message: string): FsError => ({ kind, path, message });
  const find = (path: string): Node | undefined => {
    let n: Node | undefined = root;
    for (const part of path.split("/").filter(Boolean)) n = n?.children?.get(part);
    return n;
  };
  const need = (path: string) => {
    if (path === "/root" || path.startsWith("/root/")) throw err("permission-denied", path, `Permission denied on ${path}`);
    const n = find(path);
    if (!n) throw err("not-found", path, `${path} does not exist`);
    return n;
  };
  const strip = ({ children: _c, ...e }: Node): Entry => e;
  return {
    async open() {
      await wait(250);
      return { id: 1, home: "/home/demo" };
    },
    async list(path: string, onBatch: (b: Entry[]) => void) {
      await wait(120);
      const n = need(path);
      if (n.kind !== "dir") throw err("other", path, `Not a folder: ${path}`);
      const all = [...n.children!.values()].map(strip);
      for (let i = 0; i < all.length; i += 2000) {
        onBatch(all.slice(i, i + 2000));
        if (i) await wait(4);
      }
      if (!all.length) onBatch([]);
    },
    async stat(path: string) {
      return strip(need(path));
    },
    async rename(from: string, to: string) {
      const n = need(from);
      const target = need(parentPath(to));
      const name = to.slice(to.lastIndexOf("/") + 1);
      if (target.children!.has(name)) throw err("exists", to, `${to} already exists`);
      need(parentPath(from)).children!.delete(n.name);
      n.name = name;
      target.children!.set(name, n);
    },
    async mkdir(path: string) {
      const p = need(parentPath(path));
      const name = path.slice(path.lastIndexOf("/") + 1);
      if (p.children!.has(name)) throw err("exists", path, `${path} already exists`);
      add(p, dir(name));
    },
    async chmod(path: string, mode: number) {
      need(path).mode = mode;
    },
    async remove(path: string) {
      const n = need(path);
      if (n.children?.size) throw err("other", path, `Folder not empty: ${path}`);
      need(parentPath(path)).children!.delete(n.name);
    },
    async count(path: string) {
      let c = 0;
      const walk = (n: Node) => n.children?.forEach((k) => (c++, walk(k)));
      walk(need(path));
      return c > 10_000 ? null : c;
    },
    async removeTree(path: string) {
      need(parentPath(path)).children!.delete(need(path).name);
      return [] as FsError[];
    },
    exists: (path: string) => !!find(path),
    put: (folder: string, name: string, size: number) => add(need(folder), file(name, size, 0o644, 0)),
  };
})();

// shortcut: browser-preview queue; transfers tick at 40 MB/s, "fail" in the name fails half-way.
const demoQueue = (() => {
  let listener: ((b: Batch) => void) | null = null;
  const views = new Map<number, TransferView>();
  let next = 0;
  const emit = (v: TransferView) => (views.set(v.id, v), listener?.({ changed: [v], removed: [] }));
  const timer = setInterval(() => {
    const running = [...views.values()].filter((v) => v.state.kind === "running" || v.state.kind === "queued");
    const groups = new Map<string, number>();
    for (const v of running) {
      const n = groups.get(v.group) ?? 0;
      if (n >= 3) continue;
      groups.set(v.group, n + 1);
      const done = Math.min(v.total, v.done + 4_000_000);
      if (v.name.includes("fail") && done > v.total / 2) {
        emit({ ...v, state: { kind: "failed", reason: "The connection was lost" }, rate: 0, eta: null });
        continue;
      }
      const left = v.total - done;
      emit({ ...v, done, state: left ? { kind: "running" } : { kind: "done" }, rate: left ? 40_000_000 : 0, eta: left ? Math.ceil(left / 40_000_000) : null });
    }
  }, 100);
  void timer;
  return {
    async subscribe(l: (b: Batch) => void) {
      listener = l;
      return [...views.values()];
    },
    async attach(_pane: string) {},
    async add(r: { pane: string; session: string; direction: Direction; remote: string; local: string }) {
      const id = ++next;
      const name = r.direction === "download" ? r.remote.slice(r.remote.lastIndexOf("/") + 1) : r.local.split(/[\\/]/).pop()!;
      const total = r.direction === "download" ? ((await demoFs.stat(r.remote).catch(() => null))?.size ?? 50_000_000) : 120_000_000;
      const clash = r.direction === "upload" && demoFs.exists(joinPath(r.remote, name));
      emit({ id, group: r.pane, session: r.session, direction: r.direction, name, state: clash ? { kind: "conflict", file: name } : { kind: "queued" }, files: 1, done: 0, total, rate: 0, eta: null, note: null });
      if (r.direction === "upload" && !clash) demoFs.put(r.remote, name, total);
      return id;
    },
    async act(cmd: string, id: number) {
      const v = views.get(id);
      if (!v) return;
      const kind = { transfer_pause: "paused", transfer_resume: "queued", transfer_retry: "queued", transfer_cancel: "cancelled" }[cmd] as TransferState["kind"];
      emit({ ...v, state: { kind } as TransferState, rate: 0, eta: null, name: cmd === "transfer_retry" ? v.name.replace("fail", "ok") : v.name });
    },
    async answer(id: number, r: Resolve) {
      const v = views.get(id);
      if (v) emit({ ...v, state: r === "skip" ? { kind: "done" } : { kind: "queued" }, note: r === "skip" ? `Skipped ${v.name}` : null });
    },
    async clear() {
      const removed = [...views.values()].filter((v) => ["done", "cancelled"].includes(v.state.kind)).map((v) => v.id);
      removed.forEach((id) => views.delete(id));
      listener?.({ changed: [], removed });
    },
    async items(id: number): Promise<TransferFile[]> {
      const v = views.get(id);
      return v ? [{ name: v.name, done: v.done, size: v.total, finished: v.done === v.total }] : [];
    },
  };
})();
