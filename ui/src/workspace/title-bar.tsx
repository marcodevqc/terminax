import { useEffect, useRef, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Copy, LockKeyhole, PanelLeft, LockKeyholeOpen, Minus, Plus, Settings2, Square, X } from "lucide-react";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { inTauri } from "@/lib/ipc";
import { pointerDrag } from "@/lib/pointer-drag";
import { useStore, type Tab } from "@/store";
import { paneIds } from "./layout";
import { shown } from "./broadcast";

const iconBtn =
  "grid size-8 place-items-center rounded-[var(--radius-card)] text-muted-foreground transition-[background-color,color] duration-[var(--dur-micro)] hover:bg-secondary hover:text-foreground active:bg-[var(--color-rule)] focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-[var(--color-focus)] focus-visible:transition-none disabled:opacity-55 disabled:cursor-not-allowed";

function useTabTitle(tab: Tab): string {
  return useStore((s) => {
    if (tab.kind === "settings") return "Settings";
    if (tab.kind === "vault") return "Vault";
    if (tab.title) return tab.title;
    const profile = s.paneProfiles[tab.activePane];
    if (profile) return profile.name;
    const info = s.panes[tab.activePane];
    if (info?.title) return info.title;
    if (info?.cwd) return info.cwd.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || "/";
    return "Shell";
  });
}

function TabButton({ tab, index, active }: { tab: Tab; index: number; active: boolean }) {
  const title = useTabTitle(tab);
  const [editing, setEditing] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const { activateTab, closeTab, renameTab, moveTab } = useStore.getState();
  const panes = tab.kind === "terminal" ? paneIds(tab.layout).length : 0;
  const activity = tab.kind === "terminal" && tab.activity;
  const color = useStore((s) => (tab.kind === "terminal" ? s.paneProfiles[tab.activePane]?.color : null));
  const broadcast = useStore((s) => (tab.kind === "terminal" ? shown(s.broadcast[tab.id] ?? [], paneIds(tab.layout)).length : 0));
  const burner = useStore((s) => tab.kind === "terminal" && paneIds(tab.layout).some((id) => s.paneOpts[id]?.burner));

  useEffect(() => {
    if (editing) input.current?.select();
  }, [editing]);

  return (
    <div
      role="presentation"
      data-drop={index}
      onPointerDown={(e) => {
        if (!editing) pointerDrag(e, (to) => Number(to) !== index && moveTab(index, Number(to)));
      }}
      className={[
        "group relative flex h-full min-w-0 max-w-56 shrink items-center gap-[var(--space-2xs)] pl-[var(--space-sm)] pr-[var(--space-2xs)]",
        active ? "bg-background text-foreground" : "text-muted-foreground hover:text-foreground",
        "data-[drop-over]:shadow-[inset_2px_0_0_var(--color-accent)]",
      ].join(" ")}
    >
      {active && <span aria-hidden className="absolute inset-x-0 top-0 h-[2px] bg-[var(--color-accent)]" />}
      {editing ? (
        <input
          ref={input}
          aria-label="Tab name"
          defaultValue={tab.kind === "terminal" ? (tab.title ?? title) : title}
          className="h-7 w-36 rounded-[var(--radius-sm)] bg-secondary px-[var(--space-xs)] text-foreground outline-none focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-[var(--color-focus)]"
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              renameTab(tab.id, e.currentTarget.value);
              setEditing(false);
            } else if (e.key === "Escape") setEditing(false);
          }}
          onBlur={(e) => {
            renameTab(tab.id, e.currentTarget.value);
            setEditing(false);
          }}
        />
      ) : (
        <button
          type="button"
          role="tab"
          id={`tab-${tab.id}`}
          aria-selected={active}
          aria-controls={`tabpanel-${tab.id}`}
          tabIndex={active ? 0 : -1}
          onClick={() => activateTab(tab.id)}
          onDoubleClick={() => tab.kind === "terminal" && setEditing(true)}
          onAuxClick={(e) => e.button === 1 && closeTab(tab.id)}
          className="flex h-full min-w-0 items-center gap-[var(--space-xs)] outline-none focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-[var(--color-focus)]"
        >
          {color && <span aria-hidden className="size-2 shrink-0 rounded-full" style={{ background: color }} />}
          <span className="truncate">{title}</span>
          {panes > 1 && <span className="tabular-nums text-muted-foreground">{panes}</span>}
          {burner && <span className="text-[length:var(--text-xs)] text-[var(--color-accent)]">Burner</span>}
          {broadcast > 0 && (
            <span className="rounded-[var(--radius-sm)] bg-[var(--color-accent)] px-1 text-[length:var(--text-xs)] tabular-nums text-[var(--color-accent-ink)]" title={`Broadcast Input to ${broadcast} ${broadcast === 1 ? "Pane" : "Panes"}`}>
              <span className="sr-only">Broadcast to </span>
              {broadcast}
            </span>
          )}
          {activity && (
            <span className="size-1.5 shrink-0 rounded-full bg-[var(--color-accent)]" role="img" aria-label="New output" />
          )}
        </button>
      )}
      <button
        type="button"
        aria-label={`Close ${title}`}
        onClick={() => closeTab(tab.id)}
        className={`${iconBtn} size-6 ${active ? "" : "opacity-0 group-hover:opacity-100 focus-visible:opacity-100"}`}
      >
        <X className="size-3.5" aria-hidden />
      </button>
    </div>
  );
}

function WindowControls() {
  const [max, setMax] = useState(false);
  useEffect(() => {
    if (!inTauri) return;
    const w = getCurrentWindow();
    void w.isMaximized().then(setMax);
    const un = w.onResized(() => void w.isMaximized().then(setMax));
    return () => void un.then((f) => f());
  }, []);
  if (!inTauri) return null;
  const w = getCurrentWindow();
  const btn = "grid h-full w-11 place-items-center text-muted-foreground transition-[background-color,color] duration-[var(--dur-micro)] hover:bg-secondary hover:text-foreground focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-[var(--color-focus)] focus-visible:transition-none";
  return (
    <div className="flex h-full">
      <button type="button" aria-label="Minimise" className={btn} onClick={() => void w.minimize()}>
        <Minus className="size-4" aria-hidden />
      </button>
      <button type="button" aria-label={max ? "Restore" : "Maximise"} className={btn} onClick={() => void w.toggleMaximize()}>
        {max ? <Copy className="size-3.5 -scale-x-100" aria-hidden /> : <Square className="size-3.5" aria-hidden />}
      </button>
      <button type="button" aria-label="Close window" className={`${btn} hover:bg-[var(--color-error)] hover:text-white`} onClick={() => void w.close()}>
        <X className="size-4" aria-hidden />
      </button>
    </div>
  );
}

export function TitleBar() {
  const tabs = useStore((s) => s.tabs);
  const activeTab = useStore((s) => s.activeTab);
  const { newTab, openSettings, openVault, activateTab } = useStore.getState();
  const vault = useStore((s) => s.vault);
  const sidebar = useStore((s) => s.sidebar);
  const vaultLabel = !vault?.exists ? "Create your Vault" : vault.unlocked ? "Vault unlocked" : "Vault locked";

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
    const i = tabs.findIndex((t) => t.id === activeTab);
    const next = tabs[(i + (e.key === "ArrowRight" ? 1 : -1) + tabs.length) % tabs.length];
    if (next) {
      activateTab(next.id);
      requestAnimationFrame(() => document.getElementById(`tab-${next.id}`)?.focus());
    }
  };

  return (
    <header data-tauri-drag-region className="flex h-[var(--h-titlebar)] min-w-0 items-stretch border-b border-border bg-card">
      <div className="flex items-center pl-[var(--space-2xs)]">
        <Tooltip>
          <TooltipTrigger asChild>
            <button type="button" aria-label="Profiles" aria-pressed={sidebar} className={iconBtn} onClick={() => useStore.getState().toggleSidebar()}>
              <PanelLeft className="size-4" aria-hidden />
            </button>
          </TooltipTrigger>
          <TooltipContent>Profiles, Ctrl+Shift+B</TooltipContent>
        </Tooltip>
      </div>
      <span data-tauri-drag-region className="flex items-center pr-[var(--space-md)] pl-[var(--space-xs)] font-semibold text-foreground">
        terminax
      </span>
      <div role="tablist" aria-label="Tabs" onKeyDown={onKeyDown} className="flex min-w-0 items-stretch overflow-x-auto [scrollbar-width:none]">
        {tabs.map((t, i) => (
          <TabButton key={t.id} tab={t} index={i} active={t.id === activeTab} />
        ))}
      </div>
      <div className="flex items-center px-[var(--space-2xs)]">
        <Tooltip>
          <TooltipTrigger asChild>
            <button type="button" aria-label="New tab" className={iconBtn} onClick={() => newTab()}>
              <Plus className="size-4" aria-hidden />
            </button>
          </TooltipTrigger>
          <TooltipContent>New tab, Ctrl+Shift+T</TooltipContent>
        </Tooltip>
      </div>
      <div data-tauri-drag-region className="min-w-[var(--space-xl)] flex-1" />
      <div className="flex items-center gap-[var(--space-3xs)] px-[var(--space-2xs)]">
        <Tooltip>
          <TooltipTrigger asChild>
            <button type="button" aria-label={vaultLabel} className={iconBtn} onClick={openVault}>
              {vault?.unlocked ? <LockKeyholeOpen className="size-4 text-[var(--color-accent)]" aria-hidden /> : <LockKeyhole className="size-4" aria-hidden />}
            </button>
          </TooltipTrigger>
          <TooltipContent>{vault?.unlocked ? "Vault unlocked. Ctrl+Shift+L locks it" : vaultLabel}</TooltipContent>
        </Tooltip>
        <Tooltip>
          <TooltipTrigger asChild>
            <button type="button" aria-label="Settings" className={iconBtn} onClick={openSettings}>
              <Settings2 className="size-4" aria-hidden />
            </button>
          </TooltipTrigger>
          <TooltipContent>Settings, Ctrl+,</TooltipContent>
        </Tooltip>
      </div>
      <WindowControls />
    </header>
  );
}
