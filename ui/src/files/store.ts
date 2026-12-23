// File Panels (one per SSH Pane, opened on demand) and the Transfer Queue.

import { create } from "zustand";
import { open as pickFolder } from "@tauri-apps/plugin-dialog";
import { inTauri } from "@/lib/ipc";
import { useStore } from "@/store";
import { sftpClose, sftpOpen, transferAdd, transferAttach, transferSetLimit, transfersKept, transfersRestore, transferSubscribe, type Kept, type TransferView } from "./ipc";

export const unfinished = (v: TransferView) => !["done", "cancelled"].includes(v.state.kind);

type Files = {
  /** Panes with their File Panel showing. */
  open: Record<string, boolean>;
  transfers: Record<number, TransferView>;
  drawer: boolean;
  /** Transfers kept from the last run, for the Profile a Pane just connected to. */
  offer: { pane: string; profile: string; kept: Kept[] } | null;
  subscribed: boolean;

  subscribe: () => Promise<void>;
  toggle: (pane?: string) => void;
  setDrawer: (open?: boolean) => void;
  forget: (pane: string) => void;
  /** A Pane's backend Session changed (connected, reconnected or ended). */
  sessionChanged: (pane: string, session: number | null) => void;
  upload: (pane: string, folder: string, paths: string[]) => Promise<void>;
  /** Ask where to, then download `remote`. Returns false when the user cancelled. */
  download: (pane: string, remote: string) => Promise<boolean>;
  resumeKept: () => Promise<void>;
  dismissOffer: () => void;
};

// One SFTP Session per Pane Session, shared by its File Panel and its Transfers.
const sftps = new Map<string, { session: number; opened: Promise<{ id: number; home: string }> }>();

/** The SFTP Session on `pane`'s current Session; opened once, and Transfers attached to it. */
export function sftpFor(pane: string, session: number): Promise<{ id: number; home: string }> {
  const have = sftps.get(pane);
  if (have?.session === session) return have.opened;
  if (have) void have.opened.then((s) => sftpClose(s.id), () => {});
  const opened = sftpOpen(session).then(async (s) => {
    await transferAttach(pane, s.id);
    return s;
  });
  opened.catch(() => sftps.get(pane)?.opened === opened && sftps.delete(pane));
  sftps.set(pane, { session, opened });
  return opened;
}

const paneLabel = (pane: string) => {
  const p = useStore.getState().paneProfiles[pane];
  return { session: p ? p.name : "Session", profile: p?.id ?? null };
};

export const useFiles = create<Files>((set, get) => ({
  open: {},
  transfers: {},
  drawer: false,
  offer: null,
  subscribed: false,

  async subscribe() {
    if (get().subscribed) return;
    set({ subscribed: true });
    void transferSetLimit(useStore.getState().config.files.transfers_per_session);
    const all = await transferSubscribe(({ changed, removed }) =>
      set((s) => {
        const transfers = { ...s.transfers };
        for (const v of changed) transfers[v.id] = v;
        for (const id of removed) delete transfers[id];
        return { transfers };
      }),
    );
    set((s) => ({ transfers: { ...Object.fromEntries(all.map((v) => [v.id, v])), ...s.transfers } }));
  },

  toggle(pane) {
    const s = useStore.getState();
    const t = s.tabs.find((t) => t.id === s.activeTab);
    const id = pane ?? (t?.kind === "terminal" ? t.activePane : undefined);
    if (id) set((f) => ({ open: { ...f.open, [id]: !f.open[id] } }));
  },

  setDrawer(open) {
    set((s) => ({ drawer: open ?? !s.drawer }));
  },

  forget(pane) {
    const have = sftps.get(pane);
    if (have) void have.opened.then((s) => sftpClose(s.id), () => {});
    sftps.delete(pane);
    set((s) => {
      const { [pane]: _gone, ...open } = s.open;
      return { open, offer: s.offer?.pane === pane ? null : s.offer };
    });
  },

  sessionChanged(pane, session) {
    if (session === null) return;
    // Waiting Transfers of this Pane resume on the new connection, even with the panel closed.
    if (Object.values(get().transfers).some((v) => v.group === pane && unfinished(v))) void sftpFor(pane, session).catch(() => {});
    const profile = useStore.getState().paneProfiles[pane]?.id;
    if (profile && inTauri)
      void transfersKept().then((all) => {
        const kept = all.filter((k) => k.profile === profile);
        if (kept.length) set({ offer: { pane, profile, kept }, drawer: true });
      });
  },

  async upload(pane, folder, paths) {
    const { session, profile } = paneLabel(pane);
    for (const local of paths) await transferAdd({ pane, session, profile, direction: "upload", remote: folder, local });
    set({ drawer: true });
  },

  async download(pane, remote) {
    const last = useStore.getState().config.files.download_dir;
    let dir: string | null = "/home/demo/Downloads";
    if (inTauri) {
      const picked = await pickFolder({ directory: true, defaultPath: last ?? undefined, title: "Download to" });
      dir = typeof picked === "string" ? picked : null;
    }
    if (!dir) return false;
    if (dir !== last) useStore.getState().updateConfig((c) => void (c.files.download_dir = dir));
    const { session, profile } = paneLabel(pane);
    await transferAdd({ pane, session, profile, direction: "download", remote, local: dir });
    set({ drawer: true });
    return true;
  },

  async resumeKept() {
    const o = get().offer;
    if (!o) return;
    set({ offer: null });
    await transfersRestore(o.profile, o.pane);
    const session = useStore.getState().panes[o.pane]?.session;
    if (session != null) await sftpFor(o.pane, session).catch(() => {});
  },

  dismissOffer() {
    set({ offer: null });
  },
}));
