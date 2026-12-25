import { useEffect, useRef, useState } from "react";
import { fireTrigger, paneSet } from "@/highlights/store";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuRadioGroup,
  ContextMenuRadioItem,
  ContextMenuSeparator,
  ContextMenuShortcut,
  ContextMenuSub,
  ContextMenuSubContent,
  ContextMenuSubTrigger,
  ContextMenuTrigger,
} from "@/components/ui/context-menu";
import { activeTheme, useStore } from "@/store";
import { paneIds } from "@/workspace/layout";
import { others } from "@/workspace/broadcast";
import { startIn } from "@/workspace/persist";
import { createHost, getHost, TermHost } from "./host";
import { FindBar } from "./find-bar";
import { newSnippet, useSnippets } from "@/snippets/store";
import { PasteGuard } from "./paste-guard";
import { SshOverlay } from "./ssh-overlay";
import { StatsStrip } from "./stats-strip";
import { statsOn } from "./stats";
import { stopLog, useLogs } from "./logs";
import { useHints } from "@/workspace/shortcuts";

let audio: AudioContext | null = null;
function beep() {
  audio ??= new AudioContext();
  const o = audio.createOscillator();
  const g = audio.createGain();
  o.frequency.value = 880;
  g.gain.setValueAtTime(0.06, audio.currentTime);
  g.gain.exponentialRampToValueAtTime(0.0001, audio.currentTime + 0.12);
  o.connect(g).connect(audio.destination);
  o.start();
  o.stop(audio.currentTime + 0.12);
}

function ring(paneId: string) {
  const bell = useStore.getState().config.terminal.bell;
  if (bell === "sound") beep();
  else if (bell === "visual") useStore.getState().ringBell(paneId);
}

function makeHost(paneId: string): TermHost {
  const s = useStore.getState();
  const host = new TermHost(s.config, activeTheme(s), s.chrome?.rule ?? "#2a2d33", {
    info: (info) => useStore.getState().setPaneInfo(paneId, info),
    activity: () => useStore.getState().markActivity(paneId),
    bell: () => ring(paneId),
    rules: () => paneSet(paneId),
    trigger: (t, line) => fireTrigger(paneId, t, line, () => ring(paneId)),
    pasteRequest: (req) => useStore.getState().requestPaste(paneId, req),
    isActive: () => {
      const st = useStore.getState();
      const tab = st.tabs.find((t) => t.id === st.activeTab);
      return tab?.kind === "terminal" && tab.activePane === paneId;
    },
    connected: () => void useStore.getState().refreshRecent(),
    forward: (f) => useStore.getState().setForward(paneId, f),
    fanout: () => {
      const st = useStore.getState();
      const tab = st.tabs.find((t) => t.kind === "terminal" && paneIds(t.layout).includes(paneId));
      if (tab?.kind !== "terminal") return [];
      const live = (id: string) => st.panes[id]?.session != null && !st.panes[id]?.exited;
      return others(st.broadcast[tab.id] ?? [], paneIds(tab.layout), paneId, live).flatMap((id) => getHost(id) ?? []);
    },
  });
  host.profile = s.paneProfiles[paneId] ?? null;
  host.opts = s.paneOpts[paneId] ?? {};
  const phase = s.panes[paneId]?.ssh?.phase;
  host.held = phase === "restored" || phase === "missing";
  host.startIn = startIn.get(paneId) ?? null;
  startIn.delete(paneId);
  return host;
}

export function TerminalPane({ paneId, active, visible, dimmed }: { paneId: string; active: boolean; visible: boolean; dimmed: boolean }) {
  const box = useRef<HTMLDivElement>(null);
  const [findOpen, setFindOpen] = useState(false);
  const [hasSelection, setHasSelection] = useState(false);
  const vaultOpen = useSnippets((s) => s.list !== null);
  const bell = useStore((s) => s.bells[paneId] ?? 0);
  const rightClick = useStore((s) => s.config.terminal.right_click);
  const pending = useStore((s) => s.pasteRequests[paneId]);
  const exited = useStore((s) => s.panes[paneId]?.exited ?? false);
  const logging = useLogs((s) => !!s.on[paneId]);
  const hints = useHints();
  const recording = useSnippets((s) => s.recording?.paneId === paneId);
  const ssh = useStore((s) => s.panes[paneId]?.ssh ?? null);
  const profile = useStore((s) => s.paneProfiles[paneId]);
  const stats = useStore((s) => statsOn(s.config, s.paneProfiles[paneId]));

  useEffect(() => {
    const el = box.current!;
    const host = createHost(paneId, () => makeHost(paneId));
    host.attach(el);
    const ro = new ResizeObserver(() => host.scheduleFit());
    ro.observe(el);
    return () => ro.disconnect();
  }, [paneId]);

  // While an SSH prompt covers the Pane, it owns focus, not the terminal underneath.
  const covered = useStore((s) => (s.panes[paneId]?.ssh ?? null) !== null);
  useEffect(() => {
    if (active && visible && !covered) getHost(paneId)?.focus();
  }, [active, visible, paneId, covered]);

  useEffect(() => {
    if (!active) return;
    const open = () => setFindOpen(true);
    window.addEventListener("terminax:find", open);
    return () => window.removeEventListener("terminax:find", open);
  }, [active]);

  const host = () => getHost(paneId);
  const { splitPane, closePane, focusPane } = useStore.getState();
  const tab = useStore((s) => s.tabs.find((t) => t.kind === "terminal" && paneIds(t.layout).includes(paneId)));
  const multiPane = tab?.kind === "terminal" && tab.layout.type === "split";
  const zoomed = tab?.kind === "terminal" && tab.zoomed;
  const broadcasting = useStore((s) => (tab ? (s.broadcast[tab.id]?.includes(paneId) ?? false) : false));

  const surface = (
    <div
      className="relative flex h-full w-full flex-col overflow-hidden bg-background"
      onPointerDownCapture={() => focusPane(paneId)}
      onContextMenu={(e) => {
        if (rightClick === "paste") {
          e.preventDefault();
          void host()?.pasteFromClipboard();
        } else if (rightClick === "select-word") e.preventDefault();
        else setHasSelection(host()?.term.hasSelection() ?? false);
      }}
    >
      <div className="relative min-h-0 flex-1">
        <div ref={box} className="absolute inset-0" />
      </div>
      {stats && !ssh && !exited && <StatsStrip paneId={paneId} visible={visible} />}
      {findOpen && <FindBar paneId={paneId} onClose={() => (setFindOpen(false), host()?.focus())} />}
      {pending !== undefined && <PasteGuard paneId={paneId} req={pending} />}
      {/* Inactive Panes recede so the focused one is obvious; this layer never takes input. */}
      <div
        aria-hidden
        className={`pointer-events-none absolute inset-0 bg-background transition-opacity duration-[var(--dur-short)] ${dimmed ? "opacity-35" : "opacity-0"}`}
      />
      {bell > 0 && <div key={bell} aria-hidden className="pointer-events-none absolute inset-0 bg-[var(--color-paper-3)] animate-out fade-out-0 duration-200 fill-mode-forwards" />}
      {profile && ssh && <SshOverlay paneId={paneId} profile={profile} state={ssh} active={active && visible} />}
      {exited && (
        <div className="absolute bottom-[var(--space-sm)] right-[var(--space-md)] flex items-center gap-[var(--space-xs)] rounded-[var(--radius-card)] border border-border bg-card px-[var(--space-sm)] py-[var(--space-2xs)] text-muted-foreground">
          {profile ? "Disconnected." : "Session ended."}
          {profile && (
            <button type="button" className="text-foreground underline underline-offset-2 hover:text-[var(--color-accent)] focus-visible:outline-2 focus-visible:outline-[var(--color-focus)]" onClick={() => void host()?.connectSsh()}>
              Reconnect
            </button>
          )}
          <button type="button" className="text-foreground underline underline-offset-2 hover:text-[var(--color-accent)] focus-visible:outline-2 focus-visible:outline-[var(--color-focus)]" onClick={() => closePane(paneId)}>
            Close pane
          </button>
        </div>
      )}
    </div>
  );

  if (rightClick !== "menu") return surface;

  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>{surface}</ContextMenuTrigger>
      <ContextMenuContent className="w-60">
        <ContextMenuItem disabled={!hasSelection} onSelect={() => host()?.copySelection()}>
          Copy {hints.copy && <ContextMenuShortcut>{hints.copy}</ContextMenuShortcut>}
        </ContextMenuItem>
        <ContextMenuItem onSelect={() => void host()?.pasteFromClipboard()}>
          Paste {hints.paste && <ContextMenuShortcut>{hints.paste}</ContextMenuShortcut>}
        </ContextMenuItem>
        <ContextMenuItem onSelect={() => host()?.term.selectAll()}>Select all</ContextMenuItem>
        {vaultOpen && (
          <ContextMenuItem disabled={!hasSelection} onSelect={() => useSnippets.getState().edit(newSnippet(host()?.term.getSelection().trimEnd() ?? ""))}>
            New Snippet from selection
          </ContextMenuItem>
        )}
        <ContextMenuItem onSelect={() => host()?.copyLastOutput()}>
          Copy last command output <ContextMenuShortcut>{hints["copy-output"]}</ContextMenuShortcut>
        </ContextMenuItem>
        <ContextMenuSeparator />
        <ContextMenuItem onSelect={() => setFindOpen(true)}>
          Find <ContextMenuShortcut>{hints["find"]}</ContextMenuShortcut>
        </ContextMenuItem>
        <ContextMenuItem onSelect={() => host()?.term.clear()}>Clear scrollback</ContextMenuItem>
        <ContextMenuSeparator />
        <ContextMenuItem onSelect={() => splitPane("row", paneId)}>
          Split right <ContextMenuShortcut>{hints["split-right"]}</ContextMenuShortcut>
        </ContextMenuItem>
        <ContextMenuItem onSelect={() => splitPane("column", paneId)}>
          Split down <ContextMenuShortcut>{hints["split-down"]}</ContextMenuShortcut>
        </ContextMenuItem>
        {multiPane && (
          <ContextMenuItem onSelect={() => { focusPane(paneId); useStore.getState().toggleZoom(); }}>
            {zoomed ? "Restore pane" : "Maximize pane"} <ContextMenuShortcut>{hints["zoom"]}</ContextMenuShortcut>
          </ContextMenuItem>
        )}
        <ContextMenuItem onSelect={() => useStore.getState().toggleBroadcast(paneId)}>{broadcasting ? "Stop Broadcast Input here" : "Broadcast Input to this Pane"}</ContextMenuItem>
        {multiPane && (
          <ContextMenuItem onSelect={() => useStore.getState().toggleBroadcast(undefined, true)}>
            Broadcast to all Panes in this Tab <ContextMenuShortcut>{hints["broadcast-all"]}</ContextMenuShortcut>
          </ContextMenuItem>
        )}
        <ContextMenuItem disabled={!recording && exited} onSelect={() => (recording ? useSnippets.getState().stopRecording() : useSnippets.getState().record(paneId))}>
          {recording ? "Stop recording the Macro" : "Record a Macro"}
        </ContextMenuItem>
        <ContextMenuItem disabled={!logging && (exited || !!useStore.getState().paneOpts[paneId]?.burner)} onSelect={() => (logging ? void stopLog(paneId) : useLogs.setState({ asking: paneId }))}>
          {logging ? "Stop logging this Session" : "Log this Session…"}
        </ContextMenuItem>
        {profile?.protocol === "serial" && (
          <>
            <ContextMenuSeparator />
            <ContextMenuItem disabled={exited} onSelect={() => getHost(paneId)?.sendBreak()}>
              Send Break
            </ContextMenuItem>
            <ContextMenuSub>
              <ContextMenuSubTrigger>Enter sends</ContextMenuSubTrigger>
              <ContextMenuSubContent>
                <ContextMenuRadioGroup value={getHost(paneId)?.enter ?? profile.serial?.enter ?? "cr"} onValueChange={(v) => getHost(paneId)?.setEnter(v as "cr" | "lf" | "cr-lf")}>
                  <ContextMenuRadioItem value="cr">CR</ContextMenuRadioItem>
                  <ContextMenuRadioItem value="lf">LF</ContextMenuRadioItem>
                  <ContextMenuRadioItem value="cr-lf">CR LF</ContextMenuRadioItem>
                </ContextMenuRadioGroup>
              </ContextMenuSubContent>
            </ContextMenuSub>
          </>
        )}
        <ContextMenuSeparator />
        <ContextMenuItem onSelect={() => closePane(paneId)}>
          Close pane <ContextMenuShortcut>{hints["close-pane"]}</ContextMenuShortcut>
        </ContextMenuItem>
      </ContextMenuContent>
    </ContextMenu>
  );
}
