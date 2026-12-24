// Workspace restore (ADR 0016): the Tabs, splits and what each Pane showed, in and out of the
// Vault's form (workspace.rs). Pure, so it is tested without React. Burner Panes never go in.

import type { SavedNode, SavedWorkspace } from "@/lib/ipc";
import type { Profile } from "@/profiles/model";
import type { Tab, TerminalTab } from "@/store";
import { close, paneIds, type LayoutNode } from "./layout";

/** What the serializer reads of each Pane. */
export type PaneFacts = {
  /** The saved Profile it came from; a quick connect has none worth keeping. */
  profile: string | null;
  burner: boolean;
  /** The local shell's folder. */
  cwd: string | null;
  /** The File Panel's folder when open; `""` when open but not yet listed. */
  files: string | null;
};

/** The layout to keep, or null when nothing is left to restore. */
export function serialize(tabs: Tab[], activeTab: string, facts: (paneId: string) => PaneFacts): SavedWorkspace | null {
  const out: SavedWorkspace["tabs"] = [];
  let active = 0;
  for (const t of tabs) {
    if (t.kind !== "terminal") continue;
    let layout: LayoutNode | null = t.layout;
    for (const id of paneIds(t.layout)) if (facts(id).burner && layout) layout = close(layout, id);
    if (!layout) continue;
    if (t.id === activeTab) active = out.length;
    const ids = paneIds(layout);
    out.push({ title: t.title, layout: save(layout, facts), activePane: ids.includes(t.activePane) ? t.activePane : ids[0]!, zoomed: t.zoomed && ids.includes(t.activePane) });
  }
  return out.length ? { tabs: out, activeTab: active } : null;
}

function save(n: LayoutNode, facts: (id: string) => PaneFacts): SavedNode {
  if (n.type === "split") return { type: "split", dir: n.dir, children: n.children.map((c) => save(c, facts)), sizes: n.sizes };
  const f = facts(n.id);
  return { type: "pane", id: n.id, profile: f.profile, cwd: f.profile ? null : f.cwd, files: f.files };
}

/** How a restored Pane starts: a local shell in its folder, a remote one waiting for Reconnect,
 * or one whose Profile is gone (`missing`: its saved id). */
export type Restored = { profile: Profile | null; missing: string | null; cwd: string | null; files: string | null };

/** Tabs for the store, with fresh ids so they never meet a live Pane's. */
export function restore(w: SavedWorkspace, profiles: Profile[], uid: () => string): { tabs: TerminalTab[]; active: number; panes: Record<string, Restored> } {
  const panes: Record<string, Restored> = {};
  const ids = new Map<string, string>();
  const load = (n: SavedNode): LayoutNode => {
    if (n.type === "split") return { type: "split", id: uid(), dir: n.dir, children: n.children.map(load), sizes: n.sizes };
    const id = uid();
    ids.set(n.id, id);
    const profile = n.profile ? (profiles.find((p) => p.id === n.profile) ?? null) : null;
    panes[id] = { profile, missing: n.profile && !profile ? n.profile : null, cwd: n.cwd ?? null, files: n.files ?? null };
    return { type: "pane", id };
  };
  const tabs = w.tabs.map((t): TerminalTab => {
    const layout = load(t.layout);
    return { kind: "terminal", id: uid(), title: t.title, layout, activePane: ids.get(t.activePane) ?? paneIds(layout)[0]!, activity: false, zoomed: t.zoomed };
  });
  return { tabs, active: Math.min(w.activeTab, tabs.length - 1), panes };
}
