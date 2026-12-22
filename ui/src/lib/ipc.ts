// Typed wrappers over the Tauri commands. Outside Tauri (plain browser, for design review and
// screenshots) a small demo backend stands in so the UI still renders and echoes input.

import { Channel, invoke } from "@tauri-apps/api/core";
import type { Config, ShellSpec, Theme } from "@/theme/types";
import { DEFAULT_CONFIG } from "@/theme/types";
import type { Profile } from "@/profiles/model";
import builtinThemes from "../../../crates/terminax-core/src/themes.json";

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
  | { kind: "unknown-host"; keyType: string; fingerprint: string; key: string }
  | { kind: "changed-host"; keyType: string; fingerprint: string; knownFingerprint: string }
  | { kind: "need-password" }
  | { kind: "auth-failed" }
  | { kind: "unreachable" | "other"; reason: string };

/** Where an SSH Pane stands before it has a Session. */
export type SshState =
  | { phase: "connecting" | "authenticating" }
  | { phase: "password"; error?: string }
  | { phase: "unknown-host"; keyType: string; fingerprint: string }
  | { phase: "changed-host"; keyType: string; fingerprint: string; knownFingerprint: string }
  | { phase: "failed"; reason: string };

export function failureState(e: unknown, typedPassword: boolean): SshState {
  const f = (typeof e === "object" && e && "kind" in e ? e : { kind: "other", reason: String(e) }) as Failure;
  switch (f.kind) {
    case "unknown-host":
      return { phase: "unknown-host", keyType: f.keyType, fingerprint: f.fingerprint };
    case "changed-host":
      return { phase: "changed-host", keyType: f.keyType, fingerprint: f.fingerprint, knownFingerprint: f.knownFingerprint };
    case "need-password":
      return { phase: "password" };
    case "auth-failed":
      return { phase: "password", error: typedPassword ? "The server refused this user name or password." : "The saved password was refused. Type it again." };
    default:
      return { phase: "failed", reason: f.reason.replace(/^./, (c) => c.toUpperCase()) };
  }
}

export async function sshOpen(
  profileId: string,
  cols: number,
  rows: number,
  password: string | null,
  savePassword: boolean,
  onEvent: (e: SessionEvent) => void,
  onAuthenticating: () => void,
): Promise<number> {
  if (!inTauri) return demoSsh.open(profileId, password, onEvent, onAuthenticating);
  const ch = new Channel<ArrayBuffer | { exit: number | null } | { status: string }>();
  ch.onmessage = (m) => {
    if (m instanceof ArrayBuffer) onEvent({ kind: "data", bytes: new Uint8Array(m) });
    else if ("exit" in m) onEvent({ kind: "exit", code: m.exit });
    else onAuthenticating();
  };
  return invoke<number>("ssh_open", { profileId, cols, rows, password, savePassword, onEvent: ch });
}

/** Trust the key the server presented with `fingerprint`, the one the user was shown. */
export const knownHostTrust = (host: string, port: number, fingerprint: string) =>
  inTauri ? invoke<void>("known_host_trust", { host, port, fingerprint }) : demoSsh.trust(`${host}:${port}`);

// shortcut: browser-preview SSH: the first contact asks for trust, the password is "demo", then it echoes.
const demoSsh = (() => {
  const trusted = new Set<string>();
  const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
  return {
    async open(profileId: string, password: string | null, onEvent: (e: SessionEvent) => void, onAuth: () => void) {
      const p = (await demoProfiles.list()).find((x) => x.id === profileId);
      if (!p) throw { kind: "other", reason: "this Profile no longer exists" };
      await wait(400);
      const addr = `${p.host}:${p.port}`;
      if (p.host.startsWith("staging")) throw { kind: "changed-host", keyType: "ssh-ed25519", fingerprint: "SHA256:Xn2v0dQ8pH6Jk1y9aTqLr4mWcZb7sEuNfGhI3oPdK5A", knownFingerprint: "SHA256:qF7cM2hR9tVw1xYz4LbN8eKd6sJpA3uG0iOoTnBmC5E" };
      if (!trusted.has(addr)) throw { kind: "unknown-host", keyType: "ssh-ed25519", fingerprint: "SHA256:jR4m9Qx2Lw7TzN1bVc8KdF5hYs3pGeA6uIoWnMtXq0E", key: "" };
      if (password === null) throw { kind: "need-password" };
      onAuth();
      await wait(300);
      if (password !== "demo") throw { kind: "auth-failed" };
      return demo.open(onEvent);
    },
    trust: async (addr: string) => void trusted.add(addr),
  };
})();

export const profilesList = () => (inTauri ? invoke<Profile[]>("profiles_list") : demoProfiles.list());
export const profileSave = (profile: Profile) => (inTauri ? invoke<void>("profile_save", { profile }) : demoProfiles.save(profile));
export const profileDelete = (id: string) => (inTauri ? invoke<void>("profile_delete", { id }) : demoProfiles.remove(id));

// shortcut: browser-preview Profiles, in memory; `?profiles=500` seeds many for the filter check.
const demoProfiles = (() => {
  const count = Number(new URLSearchParams(globalThis.location?.search).get("profiles") ?? 0);
  const mk = (i: number, name: string, folder: string, tags: string[], color: string | null = null): Profile => ({
    id: `demo-${i}`, name, host: `${name}.example.net`, port: 22, user: "deploy", login: "password", jump: null, folder, tags, color,
  });
  let all: Profile[] = count
    ? Array.from({ length: count }, (_, i) => mk(i, `host-${i}`, `folder-${i % 40}`, [`t${i % 7}`]))
    : [
        mk(1, "prod-web-1", "Production", ["web"], "#e06c75"),
        mk(2, "prod-db", "Production", ["db"], "#e06c75"),
        mk(3, "staging", "Staging", ["web"], "#e5c07b"),
        mk(4, "build-runner", "Staging", ["ci"]),
        mk(5, "nas", "", ["home"], "#56b6c2"),
      ];
  const unlocked = async () => {
    if (!(await demoVault.status()).unlocked) throw new Error("Unlock the Vault first");
  };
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
