// Workspace restore's glue (ADR 0016): restore once after the first unlock, then save about a
// second after the layout changes, and on quit. Nothing is saved before the restore ran, so a
// fresh start never overwrites the saved layout with its one blank Tab.

import { workspaceLoad, workspaceSave } from "@/lib/ipc";
import { useFiles } from "@/files/store";
import { isFtp, type Profile } from "@/profiles/model";
import { useStore } from "@/store";
import { restore, serialize, type PaneFacts } from "./restore";

/** Folders restored local shells start in, read once by their host. */
export const startIn = new Map<string, string>();

let restored = false;
let timer = 0;
const uid = () => crypto.randomUUID().slice(0, 8);

function facts(id: string): PaneFacts {
  const s = useStore.getState();
  const f = useFiles.getState();
  const o = s.paneOpts[id];
  return {
    profile: o?.adhoc ? null : (s.paneProfiles[id]?.id ?? null),
    burner: !!o?.burner,
    // Shell output sets it (OSC 7): never keep a network path (the backend refuses one too).
    cwd: s.panes[id]?.cwd && !/^[\\/]{2}/.test(s.panes[id]!.cwd!) ? s.panes[id]!.cwd! : null,
    files: f.open[id] || isFtp(s.paneProfiles[id]?.protocol ?? "ssh") ? (f.folder[id] ?? "") : null,
  };
}

const saving = () => {
  const s = useStore.getState();
  return restored && !!s.vault?.unlocked && s.config.vault.restore_workspace;
};

/** Save now if anything is due; resolves when saved, never rejects. */
export async function flushWorkspace() {
  window.clearTimeout(timer);
  if (!saving()) return;
  const s = useStore.getState();
  await workspaceSave(serialize(s.tabs, s.activeTab, facts)).catch(() => {});
}

const schedule = () => {
  if (!saving()) return;
  window.clearTimeout(timer);
  timer = window.setTimeout(() => void flushWorkspace(), 1000);
};

/** The Settings toggle: off forgets what was saved. */
export function setRestore(on: boolean) {
  useStore.getState().updateConfig((c) => void (c.vault.restore_workspace = on));
  if (!on && useStore.getState().vault?.unlocked) void workspaceSave(null).catch(() => {});
}

async function restoreNow() {
  restored = true;
  const s = useStore.getState();
  if (!s.config.vault.restore_workspace) return;
  const w = await workspaceLoad().catch(() => null);
  if (!w?.tabs.length) return;
  const back = restore(w, s.profiles ?? [], uid);
  const gone = (saved: string): Profile => ({ id: saved, name: "Deleted Profile", protocol: "ssh", host: "", port: 22, user: "", logins: [], key: null, jump: null, folder: "", tags: [], color: null });
  const paneProfiles: Record<string, Profile> = {};
  const panes: Record<string, { ssh: { phase: "restored" } | { phase: "missing" } }> = {};
  const open: Record<string, boolean> = {};
  const folder: Record<string, string> = {};
  for (const [id, r] of Object.entries(back.panes)) {
    if (r.profile) {
      paneProfiles[id] = r.profile;
      panes[id] = { ssh: { phase: "restored" } };
    } else if (r.missing) {
      paneProfiles[id] = gone(r.missing);
      panes[id] = { ssh: { phase: "missing" } };
    } else if (r.cwd) startIn.set(id, r.cwd);
    if (r.files !== null) {
      if (!r.profile || !isFtp(r.profile.protocol ?? "ssh")) open[id] = true;
      if (r.files) folder[id] = r.files;
    }
  }
  useFiles.setState((f) => ({ open: { ...f.open, ...open }, folder: { ...f.folder, ...folder } }));
  // The blank Tab the app started with goes, unless it was used for something already.
  const first = s.tabs.length === 1 && s.tabs[0]!.kind === "terminal" && s.tabs[0]!.layout.type === "pane" && !s.paneProfiles[s.tabs[0]!.activePane] ? s.tabs[0]! : null;
  useStore.setState((st) => ({
    paneProfiles: { ...st.paneProfiles, ...paneProfiles },
    panes: { ...st.panes, ...panes },
    tabs: [...st.tabs, ...back.tabs],
    activeTab: back.tabs[back.active]!.id,
  }));
  if (first) useStore.getState().closeTab(first.id);
}

/** Call once at start-up, before the store's init. */
export function startWorkspace() {
  useStore.subscribe((s, prev) => {
    if (!restored && s.vault?.unlocked && s.profiles) void restoreNow();
    if (s.tabs !== prev.tabs || s.activeTab !== prev.activeTab || s.panes !== prev.panes || s.paneProfiles !== prev.paneProfiles) schedule();
  });
  useFiles.subscribe((f, prev) => {
    if (f.open !== prev.open || f.folder !== prev.folder) schedule();
  });
}
