// Server Stats (ADR 0012, M4-08): figures from the host an SSH Pane is connected to.

import { useSyncExternalStore } from "react";
import { Channel, invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { inTauri } from "@/lib/ipc";
import type { Profile } from "@/profiles/model";
import type { Config } from "@/theme/types";

export type Stats = {
  cpu: number;
  cores: number[];
  mem: { used: number; available: number; total: number };
  swap: { used: number; total: number };
  load: [number, number, number];
  uptime: number;
  netRx: number;
  netTx: number;
  ifaces: { name: string; rx: number; tx: number }[];
  disks: { mount: string; used: number; size: number }[];
  /** `df` has not answered for 30 s (a hung network mount): `disks` are its last figures. */
  disksStale: boolean;
};

export type StatsEvent = ({ kind: "stats" } & Stats) | { kind: "notLinux" } | { kind: "stalled" } | { kind: "ended" };

/** 60 seconds of samples, one every 2 s. */
export const HISTORY = 30;
/** At or over this percent a figure is shown as a warning. */
export const HIGH = 90;

export const statsOn = (config: Config, profile: Profile | null | undefined) =>
  !!profile && (profile.protocol ?? "ssh") === "ssh" && (profile.stats ?? config.terminal.server_stats);

/** Append, keeping the last `HISTORY`. */
export const push = (h: number[], v: number) => (h.length >= HISTORY ? [...h.slice(h.length - HISTORY + 1), v] : [...h, v]);

export const percent = (used: number, total: number) => (total > 0 ? Math.min(100, (used / total) * 100) : 0);

/** The filesystem with the highest share used. */
export const fullest = (disks: Stats["disks"]) =>
  disks.reduce<Stats["disks"][number] | null>((a, d) => (!a || percent(d.used, d.size) > percent(a.used, a.size) ? d : a), null);

const UNITS = ["B", "KB", "MB", "GB", "TB", "PB"];
/** 1536 → "1.5 KB"; three significant figures at most. */
export function bytes(n: number): string {
  if (!Number.isFinite(n) || n < 0) n = 0;
  let i = 0;
  while (n >= 1000 && i < UNITS.length - 1) (n /= 1024), i++;
  return `${i === 0 ? Math.round(n) : n < 10 ? n.toFixed(1) : Math.round(n)} ${UNITS[i]}`;
}
export const rate = (n: number) => `${bytes(n)}/s`;

/** Used of total in the total's unit: "3.1 / 15.6 GB". */
export function usedOf(used: number, total: number): string {
  let i = 0;
  let t = Math.max(0, total);
  while (t >= 1000 && i < UNITS.length - 1) (t /= 1024), i++;
  const u = Math.max(0, used) / 1024 ** i;
  const f = (v: number) => (v < 10 ? v.toFixed(1) : Math.round(v).toString());
  return `${f(u)} / ${f(t)} ${UNITS[i]}`;
}

export function uptime(s: number): string {
  const d = Math.floor(s / 86400);
  const h = Math.floor((s % 86400) / 3600);
  const m = Math.floor((s % 3600) / 60);
  return d ? `${d}d ${h}h` : h ? `${h}h ${m}m` : `${m}m`;
}

// IPC. Outside the app a made-up server answers, so the strip can be seen in the browser.

export async function statsStart(sessionId: number, onEvent: (e: StatsEvent) => void): Promise<void> {
  if (!inTauri) return demo.start(sessionId, onEvent);
  const ch = new Channel<StatsEvent>();
  ch.onmessage = onEvent;
  await invoke("stats_start", { sessionId, onEvent: ch });
}
export const statsPause = (sessionId: number) => (inTauri ? invoke<void>("stats_pause", { sessionId }) : demo.pause(sessionId));
export const statsResume = (sessionId: number) => (inTauri ? invoke<void>("stats_resume", { sessionId }) : demo.resume(sessionId));
export const statsStop = (sessionId: number) => (inTauri ? invoke<void>("stats_stop", { sessionId }) : demo.stop(sessionId));

// Whether the window is on screen: hidden or minimised windows sample nothing.

let shown = typeof document === "undefined" || !document.hidden;
const listeners = new Set<() => void>();
const set = (v: boolean) => v !== shown && ((shown = v), listeners.forEach((l) => l()));
if (typeof document !== "undefined") {
  document.addEventListener("visibilitychange", () => set(!document.hidden));
  if (inTauri) {
    const w = getCurrentWindow();
    void w.onResized(() => void w.isMinimized().then((m) => set(!m && !document.hidden)));
  }
}
export const useWindowShown = () =>
  useSyncExternalStore(
    (l) => (listeners.add(l), () => void listeners.delete(l)),
    () => shown,
  );

// The browser preview's server. `?stats=worst` shows the largest figures the strip must fit;
// `?stats=notlinux`, `stalled`, `ended` and `dfstale` (disks not updated) show those states.

const demo = (() => {
  const runs = new Map<number, { emit: (e: StatsEvent) => void; timer: number | null; t: number }>();
  let mode: string | null = null;
  const GB = 1024 ** 3;
  const sample = (t: number): Stats => {
    const wave = (k: number, p = 7) => 0.5 + 0.5 * Math.sin(t / p + k);
    if (mode === "worst")
      return {
        cpu: 97.4,
        cores: Array.from({ length: 128 }, (_, i) => (i * 37) % 100),
        mem: { used: 1.93 * 1024 * GB, available: 0.07 * 1024 * GB, total: 2 * 1024 * GB },
        swap: { used: 60 * GB, total: 64 * GB },
        load: [127.84, 120.5, 99.02],
        uptime: 9_999 * 86400,
        netRx: 5e9 * wave(0),
        netTx: 4.6e9 * wave(1),
        ifaces: Array.from({ length: 12 }, (_, i) => ({ name: i ? `enp${i}s0f${i % 4}np${i % 2}` : "bond0.4094-very-long-vlan", rx: 4.9e9, tx: 1.2e9 })),
        disks: [
          { mount: "/", used: 900 * GB, size: 980 * GB },
          { mount: "/srv/data/a mount point with spaces/and a very long path that keeps going", used: 380 * 1024 * GB, size: 400 * 1024 * GB },
        ],
        disksStale: true,
      };
    return {
      cpu: 12 + 30 * wave(0, 5),
      cores: [0, 1, 2, 3].map((k) => 5 + 60 * wave(k, 4)),
      mem: { used: 5.2 * GB + GB * wave(2), available: 9.8 * GB, total: 15.6 * GB },
      swap: { used: 0.3 * GB, total: 2 * GB },
      load: [0.42 + wave(0), 0.38, 0.31],
      uptime: 1_234_567 + t * 2,
      netRx: 180_000 + 2_400_000 * wave(0, 3) ** 4,
      netTx: 20_000 + 90_000 * wave(1, 3),
      ifaces: [
        { name: "eth0", rx: 180_000, tx: 20_000 },
        { name: "docker0", rx: 0, tx: 0 },
      ],
      disks: [
        { mount: "/", used: 61 * GB, size: 98 * GB },
        { mount: "/boot/efi", used: 0.006 * GB, size: 0.5 * GB },
      ],
      disksStale: mode === "dfstale",
    };
  };
  const tick = (id: number) => {
    const r = runs.get(id);
    if (!r) return;
    if (mode === "notlinux") return r.emit({ kind: "notLinux" });
    if (mode === "ended" && r.t > 3) return r.emit({ kind: "ended" });
    if (mode === "stalled" && r.t > 3) return r.emit({ kind: "stalled" });
    r.emit({ kind: "stats", ...sample(r.t++) });
    r.timer = window.setTimeout(() => tick(id), 2000);
  };
  return {
    start(id: number, emit: (e: StatsEvent) => void) {
      this.stop(id);
      mode = new URLSearchParams(location.search).get("stats");
      runs.set(id, { emit, timer: null, t: 0 });
      // Fill the sparklines at once, as if the Pane had been open a minute.
      const r = runs.get(id)!;
      if (!mode || mode === "worst" || mode === "dfstale") for (; r.t < HISTORY - 1; ) emit({ kind: "stats", ...sample(r.t++) });
      tick(id);
      return Promise.resolve();
    },
    pause(id: number) {
      const r = runs.get(id);
      if (r?.timer) clearTimeout(r.timer), (r.timer = null);
      return Promise.resolve();
    },
    resume(id: number) {
      const r = runs.get(id);
      if (r && !r.timer) tick(id);
      return Promise.resolve();
    },
    stop(id: number) {
      this.pause(id);
      runs.delete(id);
      return Promise.resolve();
    },
  };
})();
