import { useEffect, useMemo } from "react";
import { useStore } from "@/store";
import { useFiles } from "@/files/store";
import { useSnippets } from "@/snippets/store";
import { getHost } from "@/terminal/host";
import { useCompose } from "./compose-pane";
import { chordOf, display, normal } from "./keymap";

/** `keys` is the default; Settings can rebind or clear it (M6-09): see `keysOf`. */
/** `inTerminal`: only while a terminal has focus, so a text field keeps its own copy and paste. */
export type Shortcut = { id: string; keys: string; label: string; run: () => void; inTerminal?: boolean };

const terminalFocused = () => !!document.activeElement?.closest(".xterm");

export const activePane = () => {
  const s = useStore.getState();
  const t = s.tabs.find((t) => t.id === s.activeTab);
  return t?.kind === "terminal" ? getHost(t.activePane) : undefined;
};

// Ctrl+C, Ctrl+D and every plain Ctrl or Alt+letter combination always reach the shell.
export const SHORTCUTS: Shortcut[] = [
  // Not plain Ctrl+K (the ticket's first idea): readline uses it to delete to the end of the line.
  { id: "copy", keys: "Ctrl+Shift+C", label: "Copy the selection", run: () => activePane()?.copySelection(), inTerminal: true },
  { id: "paste", keys: "Ctrl+Shift+V", label: "Paste", run: () => void activePane()?.pasteFromClipboard(), inTerminal: true },
  { id: "palette", keys: "Ctrl+Shift+P", label: "Command palette", run: () => useStore.getState().setPalette() },
  { id: "new-tab", keys: "Ctrl+Shift+T", label: "New tab", run: () => useStore.getState().newTab() },
  { id: "close-pane", keys: "Ctrl+Shift+W", label: "Close pane", run: () => useStore.getState().closePane() },
  { id: "split-right", keys: "Ctrl+Shift+D", label: "Split right", run: () => useStore.getState().splitPane("row") },
  { id: "split-down", keys: "Ctrl+Shift+E", label: "Split down", run: () => useStore.getState().splitPane("column") },
  { id: "zoom", keys: "Ctrl+Shift+Z", label: "Maximize or restore pane", run: () => useStore.getState().toggleZoom() },
  { id: "focus-left", keys: "Alt+ArrowLeft", label: "Focus pane left", run: () => useStore.getState().focusDirection("left") },
  { id: "focus-right", keys: "Alt+ArrowRight", label: "Focus pane right", run: () => useStore.getState().focusDirection("right") },
  { id: "focus-up", keys: "Alt+ArrowUp", label: "Focus pane above", run: () => useStore.getState().focusDirection("up") },
  { id: "focus-down", keys: "Alt+ArrowDown", label: "Focus pane below", run: () => useStore.getState().focusDirection("down") },
  { id: "find", keys: "Ctrl+Shift+F", label: "Find in pane", run: () => window.dispatchEvent(new CustomEvent("terminax:find")) },
  { id: "prev-command", keys: "Ctrl+Shift+ArrowUp", label: "Previous command", run: () => activePane()?.jumpPrompt(-1) },
  { id: "next-command", keys: "Ctrl+Shift+ArrowDown", label: "Next command", run: () => activePane()?.jumpPrompt(1) },
  { id: "copy-output", keys: "Ctrl+Shift+O", label: "Copy last command output", run: () => activePane()?.copyLastOutput() },
  // Not plain Ctrl+B: that is the tmux prefix, and plain Ctrl+letters belong to the shell.
  { id: "sidebar", keys: "Ctrl+Shift+B", label: "Show or hide Profiles", run: () => useStore.getState().toggleSidebar() },
  { id: "file-panel", keys: "Ctrl+Shift+J", label: "Show or hide the File Panel", run: () => useFiles.getState().toggle() },
  // These two act on the File Panel of the active Pane, when it is open.
  { id: "new-folder", keys: "Ctrl+Shift+N", label: "New folder", run: () => window.dispatchEvent(new CustomEvent("terminax:new-folder")) },
  { id: "download", keys: "Ctrl+Shift+S", label: "Download the selected file", run: () => window.dispatchEvent(new CustomEvent("terminax:download")) },
  { id: "transfers", keys: "Ctrl+Shift+Y", label: "Show or hide the Transfer Queue", run: () => useFiles.getState().setDrawer() },
  { id: "compose", keys: "Ctrl+Shift+K", label: "Show or hide the compose pane", run: () => useCompose.getState().toggle() },
  { id: "broadcast-all", keys: "Ctrl+Shift+A", label: "Broadcast Input to all Panes in this Tab, or stop", run: () => useStore.getState().toggleBroadcast(undefined, true) },
  { id: "lock", keys: "Ctrl+Shift+L", label: "Lock the Vault", run: () => void useStore.getState().lockVault() },
  { id: "settings", keys: "Ctrl+,", label: "Settings", run: () => useStore.getState().openSettings() },
  { id: "next-tab", keys: "Ctrl+Tab", label: "Next tab", run: () => cycleTab(1) },
  { id: "prev-tab", keys: "Ctrl+Shift+Tab", label: "Previous tab", run: () => cycleTab(-1) },
  { id: "hud", keys: "Ctrl+Shift+F12", label: "Performance readout", run: () => useStore.getState().toggleHud() },
];

/** The keys a shortcut is on now, "" when cleared. */
export const keysOf = (s: Shortcut, bindings = useStore.getState().config.keys.bindings) => bindings[s.id] ?? s.keys;

/** For menu hints: the shortcut `id`'s keys as shown, or "" when cleared. */
export const hint = (id: string, bindings = useStore.getState().config.keys.bindings) => {
  const s = SHORTCUTS.find((x) => x.id === id);
  return s ? display(keysOf(s, bindings)) : "";
};

/** Menu hints by shortcut id, following rebinding. */
export function useHints(): Record<string, string> {
  const bindings = useStore((st) => st.config.keys.bindings);
  return useMemo(() => Object.fromEntries(SHORTCUTS.map((s) => [s.id, hint(s.id, bindings)])), [bindings]);
}

function cycleTab(d: number) {
  const s = useStore.getState();
  const i = s.tabs.findIndex((t) => t.id === s.activeTab);
  const next = s.tabs[(i + d + s.tabs.length) % s.tabs.length];
  if (next) s.activateTab(next.id);
}

/** Set while Settings records a new binding: every key then goes there. */
export const recording = { on: false };

export function useShortcuts() {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (recording.on) return;
      const chord = chordOf(e);
      if (!chord) return;
      const bindings = useStore.getState().config.keys.bindings;
      const hit = SHORTCUTS.find((s) => keysOf(s, bindings) && normal(keysOf(s, bindings)) === chord && (!s.inTerminal || terminalFocused()));
      const snippet = hit ? undefined : useSnippets.getState().list?.find((s) => s.keys && normal(s.keys) === chord);
      if (!hit && !snippet) return;
      e.preventDefault();
      e.stopPropagation();
      if (hit) hit.run();
      else useSnippets.getState().run(snippet!);
    };
    // Capture phase runs before xterm's textarea sees the key.
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);
}
