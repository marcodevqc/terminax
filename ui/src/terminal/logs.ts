// Session logs (M6-06, ADR 0018): which Panes are logging, and where. The file is the backend's.

import { invoke } from "@tauri-apps/api/core";
import { create } from "zustand";
import { inTauri } from "@/lib/ipc";
import type { LogSpec } from "@/profiles/model";

type On = { session: number; path: string };
export const useLogs = create<{ on: Record<string, On>; error: { pane: string; text: string } | null; asking: string | null }>(() => ({ on: {}, error: null, asking: null }));

/** The file name, without its folder: what the status bar shows. */
export const fileName = (path: string) => path.split(/[\\/]/).pop() ?? path;

export async function startLog(pane: string, session: number, name: string, spec: LogSpec) {
  try {
    const path = inTauri
      ? await invoke<string>("log_start", { id: session, folder: spec.folder, name, mode: spec.raw ? "raw" : "plain", stamps: spec.stamps })
      : `${spec.folder}/${name}-demo.${spec.raw ? "raw" : "log"}`;
    useLogs.setState((s) => ({ on: { ...s.on, [pane]: { session, path } }, error: null }));
  } catch (e) {
    useLogs.setState({ error: { pane, text: String(e) } });
  }
}

export async function stopLog(pane: string) {
  const on = useLogs.getState().on[pane];
  if (!on) return;
  forget(pane);
  if (inTauri) await invoke("log_stop", { id: on.session }).catch(() => {});
}

/** The Pane's Session changed or ended: its log ended with it (the backend closes the file). */
export function forget(pane: string) {
  useLogs.setState((s) => {
    if (!s.on[pane]) return s;
    const { [pane]: _gone, ...on } = s.on;
    return { on };
  });
}

/** Whether a new Session from Profile `log` setting starts logging: never a Burner one. */
export const autoLog = (log: LogSpec | null | undefined, burner: boolean) => (!burner && log?.folder ? log : null);
