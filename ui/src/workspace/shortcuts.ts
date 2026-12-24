import { useEffect } from "react";
import { useStore } from "@/store";
import { useFiles } from "@/files/store";
import { getHost } from "@/terminal/host";
import { useCompose } from "./compose-pane";

export type Shortcut = { keys: string; label: string; run: () => void; match: (e: KeyboardEvent) => boolean };

const ctrlShift = (key: string) => (e: KeyboardEvent) => e.ctrlKey && e.shiftKey && !e.altKey && e.key.toLowerCase() === key;
const alt = (key: string) => (e: KeyboardEvent) => e.altKey && !e.ctrlKey && !e.shiftKey && !e.metaKey && e.key === key;

export const activePane = () => {
  const s = useStore.getState();
  const t = s.tabs.find((t) => t.id === s.activeTab);
  return t?.kind === "terminal" ? getHost(t.activePane) : undefined;
};

// Ctrl+C, Ctrl+D and every plain Ctrl or Alt+letter combination always reach the shell.
export const SHORTCUTS: Shortcut[] = [
  // Not plain Ctrl+K (the ticket's first idea): readline uses it to delete to the end of the line.
  { keys: "Ctrl+Shift+P", label: "Command palette", match: ctrlShift("p"), run: () => useStore.getState().setPalette() },
  { keys: "Ctrl+Shift+T", label: "New tab", match: ctrlShift("t"), run: () => useStore.getState().newTab() },
  { keys: "Ctrl+Shift+W", label: "Close pane", match: ctrlShift("w"), run: () => useStore.getState().closePane() },
  { keys: "Ctrl+Shift+D", label: "Split right", match: ctrlShift("d"), run: () => useStore.getState().splitPane("row") },
  { keys: "Ctrl+Shift+E", label: "Split down", match: ctrlShift("e"), run: () => useStore.getState().splitPane("column") },
  { keys: "Ctrl+Shift+Z", label: "Maximize or restore pane", match: ctrlShift("z"), run: () => useStore.getState().toggleZoom() },
  { keys: "Alt+←", label: "Focus pane left", match: alt("ArrowLeft"), run: () => useStore.getState().focusDirection("left") },
  { keys: "Alt+→", label: "Focus pane right", match: alt("ArrowRight"), run: () => useStore.getState().focusDirection("right") },
  { keys: "Alt+↑", label: "Focus pane above", match: alt("ArrowUp"), run: () => useStore.getState().focusDirection("up") },
  { keys: "Alt+↓", label: "Focus pane below", match: alt("ArrowDown"), run: () => useStore.getState().focusDirection("down") },
  { keys: "Ctrl+Shift+F", label: "Find in pane", match: ctrlShift("f"), run: () => window.dispatchEvent(new CustomEvent("terminax:find")) },
  { keys: "Ctrl+Shift+↑", label: "Previous command", match: (e) => e.ctrlKey && e.shiftKey && e.key === "ArrowUp", run: () => activePane()?.jumpPrompt(-1) },
  { keys: "Ctrl+Shift+↓", label: "Next command", match: (e) => e.ctrlKey && e.shiftKey && e.key === "ArrowDown", run: () => activePane()?.jumpPrompt(1) },
  { keys: "Ctrl+Shift+O", label: "Copy last command output", match: ctrlShift("o"), run: () => activePane()?.copyLastOutput() },
  // Not plain Ctrl+B: that is the tmux prefix, and plain Ctrl+letters belong to the shell.
  { keys: "Ctrl+Shift+B", label: "Show or hide Profiles", match: ctrlShift("b"), run: () => useStore.getState().toggleSidebar() },
  { keys: "Ctrl+Shift+J", label: "Show or hide the File Panel", match: ctrlShift("j"), run: () => useFiles.getState().toggle() },
  // These two act on the File Panel of the active Pane, when it is open.
  { keys: "Ctrl+Shift+N", label: "New folder", match: ctrlShift("n"), run: () => window.dispatchEvent(new CustomEvent("terminax:new-folder")) },
  { keys: "Ctrl+Shift+S", label: "Download the selected file", match: ctrlShift("s"), run: () => window.dispatchEvent(new CustomEvent("terminax:download")) },
  { keys: "Ctrl+Shift+Y", label: "Show or hide the Transfer Queue", match: ctrlShift("y"), run: () => useFiles.getState().setDrawer() },
  { keys: "Ctrl+Shift+K", label: "Show or hide the compose pane", match: ctrlShift("k"), run: () => useCompose.getState().toggle() },
  { keys: "Ctrl+Shift+A", label: "Broadcast Input to all Panes in this Tab, or stop", match: ctrlShift("a"), run: () => useStore.getState().toggleBroadcast(undefined, true) },
  { keys: "Ctrl+Shift+L", label: "Lock the Vault", match: ctrlShift("l"), run: () => void useStore.getState().lockVault() },
  { keys: "Ctrl+,", label: "Settings", match: (e) => e.ctrlKey && !e.shiftKey && e.key === ",", run: () => useStore.getState().openSettings() },
  { keys: "Ctrl+Tab", label: "Next tab", match: (e) => e.ctrlKey && !e.shiftKey && e.key === "Tab", run: () => cycleTab(1) },
  { keys: "Ctrl+Shift+Tab", label: "Previous tab", match: (e) => e.ctrlKey && e.shiftKey && e.key === "Tab", run: () => cycleTab(-1) },
  { keys: "Ctrl+Shift+F12", label: "Performance readout", match: (e) => e.ctrlKey && e.shiftKey && e.key === "F12", run: () => useStore.getState().toggleHud() },
];

function cycleTab(d: number) {
  const s = useStore.getState();
  const i = s.tabs.findIndex((t) => t.id === s.activeTab);
  const next = s.tabs[(i + d + s.tabs.length) % s.tabs.length];
  if (next) s.activateTab(next.id);
}

export function useShortcuts() {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const hit = SHORTCUTS.find((s) => s.match(e));
      if (!hit) return;
      e.preventDefault();
      e.stopPropagation();
      hit.run();
    };
    // Capture phase runs before xterm's textarea sees the key.
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);
}
