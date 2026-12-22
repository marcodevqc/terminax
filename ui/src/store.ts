import { create } from "zustand";
import { configLoad, configSave, themeDelete, themeImport, themesList, vaultLock, vaultStatus, vaultUnlockKeychain, type VaultStatus } from "@/lib/ipc";
import { applyChrome, deriveChrome, type Chrome } from "@/theme/chrome";
import { DEFAULT_CONFIG, type Config, type Theme } from "@/theme/types";
import { allHosts, disposeHost, getHost, type PaneInfo } from "@/terminal/host";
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
  pasteRequests: Record<string, string>;
  bells: Record<string, number>;
  hud: boolean;
  vault: VaultStatus | null;

  init: () => Promise<void>;
  newTab: () => void;
  closeTab: (id: string) => void;
  activateTab: (id: string) => void;
  renameTab: (id: string, title: string) => void;
  moveTab: (from: number, to: number) => void;
  openSettings: () => void;
  openVault: () => void;
  refreshVault: () => Promise<void>;
  lockVault: () => Promise<void>;
  splitPane: (dir: Dir, paneId?: string) => void;
  closePane: (paneId?: string) => void;
  focusPane: (paneId: string) => void;
  toggleZoom: () => void;
  focusDirection: (d: Direction) => void;
  resizeSplit: (splitId: string, index: number, delta: number) => void;
  setPaneInfo: (paneId: string, info: Partial<PaneInfo>) => void;
  markActivity: (paneId: string) => void;
  ringBell: (paneId: string) => void;
  requestPaste: (paneId: string, text: string | null) => void;
  updateConfig: (fn: (c: Config) => void) => void;
  importTheme: (file: File) => Promise<Theme>;
  deleteTheme: (id: string) => Promise<void>;
  toggleHud: () => void;
};

const uid = () => crypto.randomUUID().slice(0, 8);

function newTerminalTab(): TerminalTab {
  const p = uid();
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
      if (tab.kind === "terminal") paneIds(tab.layout).forEach(disposeHost);
      let tabs = s.tabs.filter((t) => t.id !== id);
      if (tabs.length === 0) tabs = [newTerminalTab()];
      const activeTab = s.activeTab === id ? (tabs[Math.min(i, tabs.length - 1)] ?? tabs[0]!).id : s.activeTab;
      return { tabs, activeTab };
    });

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

    async init() {
      const [loaded, themes] = await Promise.all([configLoad(), themesList()]);
      const first = newTerminalTab();
      set({ config: loaded.config, configWarning: loaded.warning, themes, tabs: [first], activeTab: first.id, ready: true });
      recolor();
      const vault = await vaultStatus();
      // Keychain unlock is silent: on any failure the user just sees the password field later.
      if (vault.exists && vault.keychain && (await vaultUnlockKeychain().catch(() => false))) vault.unlocked = true;
      set({ vault });
    },

    newTab() {
      const t = newTerminalTab();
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
      set({ vault: await vaultStatus() });
    },

    async lockVault() {
      await vaultLock();
      await get().refreshVault();
    },

    splitPane(dir, paneId) {
      const tab = currentTerminal();
      if (!tab) return;
      const target = paneId ?? tab.activePane;
      const p = uid();
      updateTab(tab.id, (t) => ({ ...t, layout: split(t.layout, target, dir, p, uid()), activePane: p, zoomed: false }));
    },

    closePane(paneId) {
      const tab = currentTerminal();
      if (!tab) return;
      const target = paneId ?? tab.activePane;
      const layout = close(tab.layout, target);
      disposeHost(target);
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
      set((s) => ({ panes: { ...s.panes, [paneId]: { ...s.panes[paneId], ...info } } }));
    },

    markActivity(paneId) {
      const s = get();
      const tab = s.tabs.find((t) => t.kind === "terminal" && paneIds(t.layout).includes(paneId));
      if (tab && tab.id !== s.activeTab && tab.kind === "terminal" && !tab.activity) updateTab(tab.id, (t) => ({ ...t, activity: true }));
    },

    ringBell(paneId) {
      set((s) => ({ bells: { ...s.bells, [paneId]: (s.bells[paneId] ?? 0) + 1 } }));
    },

    requestPaste(paneId, text) {
      set((s) => {
        const { [paneId]: _old, ...rest } = s.pasteRequests;
        return { pasteRequests: text === null ? rest : { ...rest, [paneId]: text } };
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
  };
});
