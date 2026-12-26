// File Panels (one per SSH Pane, opened on demand) and the Transfer Queue.

import { create } from "zustand";
import { inTauri } from "@/lib/ipc";
import { useStore } from "@/store";
import { pickDownloadFolder, sftpClose, sftpOpen, transferAdd, transferAttach, transferSetLimit, transfersKept, transfersRestore, transferSubscribe, type Kept, type Opened, type TransferView } from "./ipc";

export const unfinished = (v: TransferView) => !["done", "cancelled"].includes(v.state.kind);

type Files = {
  /** Panes with their File Panel showing. */
  open: Record<string, boolean>;
  /** Each File Panel's folder, kept for workspace restore and to start a restored one there. */
  folder: Record<string, string>;
  setFolder: (pane: string, folder: string) => void;
  transfers: Record<number, TransferView>;
  drawer: boolean;
  /** Transfers kept from the last run, for the Profile a Pane just connected to. */
  /** Kept Transfers made on the server Session `session` reaches, offered in its Pane. */
  offer: { pane: string; session: number; kept: Kept[] } | null;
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
const sftps = new Map<string, { session: number; opened: Promise<Opened> }>();

/** The SFTP Session on `pane`'s current Session; opened once, and Transfers attached to it. */
export function sftpFor(pane: string, session: number): Promise<Opened> {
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

/** An FTP Pane's File Session, opened by its own login (files/ftp-pane.tsx): the File Panel
 * finds it through `sftpFor` under the same key, and its Transfers attach to it. */
export function adoptFs(pane: string, s: Opened) {
  const have = sftps.get(pane);
  if (have && have.session !== s.id) void have.opened.then((o) => sftpClose(o.id), () => {});
  const opened = transferAttach(pane, s.id).then(() => s);
  sftps.set(pane, { session: s.id, opened });
  return opened;
}

export const paneLabel = (pane: string) => {
  const p = useStore.getState().paneProfiles[pane];
  return { session: p ? p.name : "Session", profile: p?.id ?? null };
};

export const useFiles = create<Files>((set, get) => ({
  open: {},
  folder: {},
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

  setFolder(pane, folder) {
    if (get().folder[pane] !== folder) set((s) => ({ folder: { ...s.folder, [pane]: folder } }));
  },

  forget(pane) {
    const have = sftps.get(pane);
    if (have) void have.opened.then((s) => sftpClose(s.id), () => {});
    sftps.delete(pane);
    set((s) => {
      const { [pane]: _gone, ...open } = s.open;
      const { [pane]: _f, ...folder } = s.folder;
      return { open, folder, offer: s.offer?.pane === pane ? null : s.offer };
    });
  },

  sessionChanged(pane, session) {
    if (session === null) return;
    // Waiting Transfers of this Pane resume on the new connection, even with the panel closed.
    if (Object.values(get().transfers).some((v) => v.group === pane && unfinished(v))) void sftpFor(pane, session).catch(() => {});
    if (inTauri)
      void transfersKept(session)
        .then((kept) => {
          if (kept.length) set({ offer: { pane, session, kept }, drawer: true });
        })
        .catch(() => {});
  },

  async upload(pane, folder, paths) {
    const { session, profile } = paneLabel(pane);
    for (const local of paths) await transferAdd({ pane, session, profile, direction: "upload", remote: folder, local });
    set({ drawer: true });
  },

  async download(pane, remote) {
    const last = useStore.getState().config.files.download_dir;
    const dir = await pickDownloadFolder(last);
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
    await transfersRestore(o.session, o.pane);
    await sftpFor(o.pane, o.session).catch(() => {});
  },

  dismissOffer() {
    set({ offer: null });
  },
}));
