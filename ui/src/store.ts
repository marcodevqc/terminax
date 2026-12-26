import { create } from "zustand";
import { autoLog, forget, startLog } from "@/terminal/logs";
import { configLoad, configSave, loginsList, loginsSave, profileDelete, profileSave, profilesList, profilesSave, recentProfiles, themeDelete, themeImport, themesList, vaultLock, vaultStatus, vaultUnlockKeychain, type ForwardStatus, type OpenOpts, type VaultStatus } from "@/lib/ipc";
import { noTerminal, type Profile, type SharedLogin } from "@/profiles/model";
import { toggle, toggleAll } from "@/workspace/broadcast";
import { applyChrome, deriveChrome, type Chrome } from "@/theme/chrome";
import { DEFAULT_CONFIG, type Config, type Theme } from "@/theme/types";
import { allHosts, disposeHost, getHost, type PaneInfo, type PasteRequest } from "@/terminal/host";
import { useFiles } from "@/files/store";
import { close, neighbor, pane, paneIds, resize, split, type Dir, type Direction, type LayoutNode } from "@/workspace/layout";

export type TerminalTab = { kind: "terminal"; id: string; title: string | null; layout: LayoutNode; activePane: string; activity: boolean; /** The active Pane fills the Tab. */ zoomed: boolean };
export type SettingsTab = { kind: "settings"; id: string };
export type VaultTab = { kind: "vault"; id: string };
export type Tab = TerminalTab | SettingsTab | VaultTab;

type State = {
  ready: boolean;
  config: Config;
  configWarning: string | null;
  saveError: string | null;
  themes: Theme[];
  chrome: Chrome | null;
  tabs: Tab[];
  activeTab: string;
  panes: Record<string, Partial<PaneInfo>>;
  pasteRequests: Record<string, PasteRequest>;
  bells: Record<string, number>;
  hud: boolean;
  vault: VaultStatus | null;
  /** null while the Vault is locked. */
  profiles: Profile[] | null;
  /** The Profile each Pane was opened from, as it was then: it outlives a lock or a delete. */
  paneProfiles: Record<string, Profile>;
  /** How a Pane was opened, when not plainly: through Tor once, as a Burner (ADR 0015). */
  paneOpts: Record<string, OpenOpts>;
  setForward: (paneId: string, f: ForwardStatus) => void;
  sidebar: boolean;
  /** Profile ids connected to, most recent first (from the Vault). */
  recent: string[];
  /** The Import dialog is open (profiles/import-dialog.tsx). */
  importing: boolean;
  setImporting: (on: boolean) => void;
  /** A folder the sidebar should open and focus, then clear. */
  reveal: string | null;
  revealFolder: (name: string | null) => void;
  palette: boolean;
  /** Each Tab's Panes that take Broadcast Input (workspace/broadcast.ts). */
  broadcast: Record<string, string[]>;
  /** Toggle one Pane (the active one by default), or with `all` every Pane of the active Tab. */
  toggleBroadcast: (paneId?: string, all?: boolean) => void;
  /** The Burner quick-connect dialog is open (profiles/quick-connect.tsx). */
  quick: boolean;
  setQuick: (open: boolean) => void;

  init: () => Promise<void>;
  newTab: (paneId?: string) => void;
  closeTab: (id: string) => void;
  activateTab: (id: string) => void;
  renameTab: (id: string, title: string) => void;
  moveTab: (from: number, to: number) => void;
  openSettings: () => void;
  openVault: () => void;
  refreshVault: () => Promise<void>;
  lockVault: () => Promise<void>;
  splitPane: (dir: Dir, paneId?: string, newPane?: string) => void;
  closePane: (paneId?: string) => void;
  focusPane: (paneId: string) => void;
  toggleZoom: () => void;
  focusDirection: (d: Direction) => void;
  resizeSplit: (splitId: string, index: number, delta: number) => void;
  setPaneInfo: (paneId: string, info: Partial<PaneInfo>) => void;
  markActivity: (paneId: string) => void;
  ringBell: (paneId: string) => void;
  requestPaste: (paneId: string, req: PasteRequest | null) => void;
  updateConfig: (fn: (c: Config) => void) => void;
  importTheme: (file: File) => Promise<Theme>;
  deleteTheme: (id: string) => Promise<void>;
  toggleHud: () => void;
  toggleSidebar: () => void;
  /** Open or close the command palette; no argument toggles it. */
  setPalette: (open?: boolean) => void;
  /** Re-read the recent Profiles after a connection. */
  refreshRecent: () => Promise<void>;
  saveProfile: (p: Profile) => Promise<void>;
  /** Shared Logins (M6-08); null while the Vault is locked. */
  logins: SharedLogin[] | null;
  saveProfiles: (list: Profile[]) => Promise<void>;
  saveLogins: (list: SharedLogin[]) => Promise<void>;
  deleteProfile: (id: string) => Promise<void>;
  /** In a new Tab, or with `split` beside the active Pane. `null` opens the local shell. */
  openProfile: (id: string | null, split: boolean, opts?: OpenOpts) => void;
  /** A Burner Session to a host with no Profile (SSH or Telnet). */
  quickConnect: (p: Profile) => void;
};

const uid = () => crypto.randomUUID().slice(0, 8);

function newTerminalTab(p = uid()): TerminalTab {
  return { kind: "terminal", id: uid(), title: null, layout: pane(p), activePane: p, activity: false, zoomed: false };
}

export const activeTheme = (s: Pick<State, "themes" | "config">): Theme =>
  s.themes.find((t) => t.id === s.config.appearance.theme) ?? s.themes[0]!;

let saveTimer: number | undefined;

export const useStore = create<State>((set, get) => {
  const updateTab = (id: string, fn: (t: TerminalTab) => Tab | null) =>
    set((s) => {
      const tabs: Tab[] = [];
      for (const t of s.tabs) {
        if (t.id !== id || t.kind !== "terminal") tabs.push(t);
        else {
          const r = fn(t);
          if (r) tabs.push(r);
        }
      }
      return { tabs };
    });

  const currentTerminal = (): TerminalTab | undefined => {
    const t = get().tabs.find((t) => t.id === get().activeTab);
    return t?.kind === "terminal" ? t : undefined;
  };

  const recolor = () => {
    const s = get();
    if (!s.themes.length) return;
    const theme = activeTheme(s);
    const chrome = deriveChrome(theme, s.config.appearance.accent);
    applyChrome(chrome);
    for (const h of allHosts()) h.setTheme(theme, chrome.rule);
    set({ chrome });
  };

  const removeTab = (id: string) =>
    set((s) => {
      const i = s.tabs.findIndex((t) => t.id === id);
      const tab = s.tabs[i];
      if (!tab) return s;
      if (tab.kind === "terminal") paneIds(tab.layout).forEach(forgetPane);
      let tabs = s.tabs.filter((t) => t.id !== id);
      if (tabs.length === 0) tabs = [newTerminalTab()];
      const activeTab = s.activeTab === id ? (tabs[Math.min(i, tabs.length - 1)] ?? tabs[0]!).id : s.activeTab;
      return { tabs, activeTab };
    });

  // Callers update `panes`/`paneProfiles` state themselves where they already set().
  const forgetPane = (id: string) => {
    disposeHost(id);
    useFiles.getState().forget(id);
    const { [id]: _p, ...paneProfiles } = get().paneProfiles;
    const { [id]: _o, ...paneOpts } = get().paneOpts;
    set({ paneProfiles, paneOpts });
  };

  return {
    ready: false,
    config: structuredClone(DEFAULT_CONFIG),
    configWarning: null,
    saveError: null,
    themes: [],
    chrome: null,
    tabs: [],
    activeTab: "",
    panes: {},
    pasteRequests: {},
    bells: {},
    hud: false,
    vault: null,
    profiles: null,
    logins: null,
    paneProfiles: {},
    paneOpts: {},
    quick: false,
    broadcast: {},
    sidebar: true,
    recent: [],
    importing: false,
    setImporting: (importing) => set({ importing }),
    reveal: null,
    revealFolder: (reveal) => set({ reveal }),
    palette: false,

    async init() {
      const [loaded, themes] = await Promise.all([configLoad(), themesList()]);
      const first = newTerminalTab();
      set({ config: loaded.config, configWarning: loaded.warning, themes, tabs: [first], activeTab: first.id, ready: true });
      recolor();
      const vault = await vaultStatus();
      // Keychain unlock is silent: on any failure the user just sees the password field later.
      if (vault.exists && vault.keychain && (await vaultUnlockKeychain().catch(() => false))) vault.unlocked = true;
      set({ vault, profiles: vault.unlocked ? await profilesList().catch(() => null) : null, logins: vault.unlocked ? await loginsList().catch(() => []) : null, recent: vault.unlocked ? await recentProfiles().catch(() => []) : [] });
    },

    newTab(paneId) {
      const t = newTerminalTab(paneId);
      set((s) => ({ tabs: [...s.tabs, t], activeTab: t.id }));
    },

    closeTab: removeTab,

    activateTab(id) {
      set((s) => ({ activeTab: id, tabs: s.tabs.map((t) => (t.id === id && t.kind === "terminal" ? { ...t, activity: false } : t)) }));
      const t = get().tabs.find((t) => t.id === id);
      if (t?.kind === "terminal") requestAnimationFrame(() => getHost(t.activePane)?.focus());
    },

    renameTab(id, title) {
      updateTab(id, (t) => ({ ...t, title: title.trim() || null }));
    },

    moveTab(from, to) {
      set((s) => {
        const tabs = [...s.tabs];
        const [moved] = tabs.splice(from, 1);
        if (!moved) return s;
        tabs.splice(Math.max(0, Math.min(to, tabs.length)), 0, moved);
        return { tabs };
      });
    },

    openSettings() {
      const existing = get().tabs.find((t) => t.kind === "settings");
      if (existing) return set({ activeTab: existing.id });
      const t: SettingsTab = { kind: "settings", id: uid() };
      set((s) => ({ tabs: [...s.tabs, t], activeTab: t.id }));
    },

    openVault() {
      const existing = get().tabs.find((t) => t.kind === "vault");
      if (existing) return set({ activeTab: existing.id });
      const t: VaultTab = { kind: "vault", id: uid() };
      set((s) => ({ tabs: [...s.tabs, t], activeTab: t.id }));
    },

    async refreshVault() {
      const vault = await vaultStatus();
      set({ vault, profiles: vault.unlocked ? await profilesList().catch(() => null) : null, logins: vault.unlocked ? await loginsList().catch(() => []) : null, recent: vault.unlocked ? await recentProfiles().catch(() => []) : [] });
    },

    async lockVault() {
      await vaultLock();
      await get().refreshVault();
    },

    splitPane(dir, paneId, p = uid()) {
      const tab = currentTerminal();
      if (!tab) return;
      const target = paneId ?? tab.activePane;
      updateTab(tab.id, (t) => ({ ...t, layout: split(t.layout, target, dir, p, uid()), activePane: p, zoomed: false }));
    },

    closePane(paneId) {
      const tab = currentTerminal();
      if (!tab) return;
      const target = paneId ?? tab.activePane;
      const layout = close(tab.layout, target);
      forgetPane(target);
      set((s) => {
        const { [target]: _gone, ...panes } = s.panes;
        return { panes };
      });
      if (!layout) return removeTab(tab.id);
      const ids = paneIds(layout);
      const activePane = ids.includes(tab.activePane) ? tab.activePane : ids[0]!;
      updateTab(tab.id, (t) => ({ ...t, layout, activePane, zoomed: false }));
      requestAnimationFrame(() => getHost(activePane)?.focus());
    },

    focusPane(paneId) {
      const tab = currentTerminal();
      if (!tab || tab.activePane === paneId) return;
      // Moving to another Pane leaves the maximized view, as tmux does.
      updateTab(tab.id, (t) => ({ ...t, activePane: paneId, zoomed: false }));
      getHost(paneId)?.focus();
    },

    focusDirection(d) {
      const tab = currentTerminal();
      if (!tab) return;
      const n = neighbor(tab.layout, tab.activePane, d);
      if (n) get().focusPane(n);
    },

    toggleZoom() {
      const tab = currentTerminal();
      if (!tab || paneIds(tab.layout).length < 2) return;
      updateTab(tab.id, (t) => ({ ...t, zoomed: !t.zoomed }));
      requestAnimationFrame(() => getHost(tab.activePane)?.focus());
    },

    resizeSplit(splitId, index, delta) {
      const tab = currentTerminal();
      if (tab) updateTab(tab.id, (t) => ({ ...t, layout: resize(t.layout, splitId, index, delta) }));
    },

    setPaneInfo(paneId, info) {
      const before = get().panes[paneId]?.session;
      set((s) => ({ panes: { ...s.panes, [paneId]: { ...s.panes[paneId], ...info } } }));
      if (info.session !== undefined && info.session !== before) {
        useFiles.getState().sessionChanged(paneId, info.session);
        forget(paneId);
        const p = get().paneProfiles[paneId];
        const log = autoLog(p?.log, !!get().paneOpts[paneId]?.burner);
        if (p && log && info.session !== null) void startLog(paneId, info.session, p.name, log);
      }
    },

    markActivity(paneId) {
      const s = get();
      const tab = s.tabs.find((t) => t.kind === "terminal" && paneIds(t.layout).includes(paneId));
      if (tab && tab.id !== s.activeTab && tab.kind === "terminal" && !tab.activity) updateTab(tab.id, (t) => ({ ...t, activity: true }));
    },

    ringBell(paneId) {
      set((s) => ({ bells: { ...s.bells, [paneId]: (s.bells[paneId] ?? 0) + 1 } }));
    },

    requestPaste(paneId, req) {
      set((s) => {
        const { [paneId]: _old, ...rest } = s.pasteRequests;
        return { pasteRequests: req === null ? rest : { ...rest, [paneId]: req } };
      });
    },

    updateConfig(fn) {
      const next = structuredClone(get().config);
      fn(next);
      set({ config: next });
      for (const h of allHosts()) h.setConfig(next);
      recolor();
      window.clearTimeout(saveTimer);
      saveTimer = window.setTimeout(() => {
        configSave(next).then(
          () => set({ saveError: null }),
          (e) => set({ saveError: String(e) }),
        );
      }, 400);
    },

    async importTheme(file) {
      const data = new Uint8Array(await file.arrayBuffer());
      const theme = await themeImport(file.name, data);
      set({ themes: await themesList() });
      return theme;
    },

    async deleteTheme(id) {
      await themeDelete(id);
      const themes = await themesList();
      set({ themes });
      if (get().config.appearance.theme === id) get().updateConfig((c) => void (c.appearance.theme = "graphite"));
      else recolor();
    },

    toggleHud() {
      set((s) => ({ hud: !s.hud }));
    },

    toggleSidebar() {
      set((s) => ({ sidebar: !s.sidebar }));
    },

    toggleBroadcast(paneId, all) {
      const tab = currentTerminal();
      if (!tab) return;
      const chosen = get().broadcast[tab.id] ?? [];
      // File Panels, desktops and ended Sessions are never chosen (M5-06).
      const ids = paneIds(tab.layout).filter((id) => !noTerminal(get().paneProfiles[id]?.protocol ?? "ssh") && !get().panes[id]?.exited);
      const id = paneId ?? tab.activePane;
      if (!all && !ids.includes(id) && !chosen.includes(id)) return;
      const next = all ? toggleAll(chosen, ids) : toggle(chosen, id);
      set((s) => ({ broadcast: { ...s.broadcast, [tab.id]: next } }));
    },

    setQuick(quick) {
      set({ quick });
    },

    setPalette(open) {
      set((s) => ({ palette: open ?? !s.palette }));
    },

    async refreshRecent() {
      set({ recent: await recentProfiles().catch(() => get().recent) });
    },

    async saveProfile(p) {
      await profileSave(p);
      set({ profiles: await profilesList() });
    },

    async saveProfiles(list) {
      await profilesSave(list);
      set({ profiles: await profilesList() });
    },

    async saveLogins(list) {
      await loginsSave(list);
      // Profiles using a changed or deleted Login changed with it.
      set({ logins: list, profiles: await profilesList() });
    },

    async deleteProfile(id) {
      await profileDelete(id);
      set({ profiles: await profilesList() });
    },

    setForward(paneId, f) {
      set((s) => ({ panes: { ...s.panes, [paneId]: { ...s.panes[paneId], forwards: { ...s.panes[paneId]?.forwards, [f.id]: f } } } }));
    },

    quickConnect(profile) {
      get().openProfile(null, false, { burner: true, adhoc: profile });
    },

    openProfile(id, splitIt, opts) {
      const profile = opts?.adhoc ?? (id === null ? undefined : get().profiles?.find((p) => p.id === id));
      if (id !== null && !profile) return;
      const p = uid();
      // Recorded before the Pane mounts: its host reads them when it starts the Session.
      if (profile) set((s) => ({ paneProfiles: { ...s.paneProfiles, [p]: profile } }));
      if (opts && (opts.burner || opts.torOnce)) set((s) => ({ paneOpts: { ...s.paneOpts, [p]: opts } }));
      if (splitIt && currentTerminal()) get().splitPane("row", undefined, p);
      else get().newTab(p);
      requestAnimationFrame(() => getHost(p)?.focus());
    },
  };
});
