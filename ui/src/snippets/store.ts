// Snippets in the UI (M6-02): the list from the Vault, the one being edited, and the one waiting
// for its variables. Running types through the Pane's paste path, so the paste guard and
// Broadcast Input apply as to any paste.

import { create } from "zustand";
import { snippetsList, snippetsSave } from "@/lib/ipc";
import { getHost } from "@/terminal/host";
import { useStore } from "@/store";
import { asks, fill, type Context, type Snippet } from "./model";

type Snippets = {
  /** null while the Vault is locked. */
  list: Snippet[] | null;
  error: string | null;
  /** The editor is open on this Snippet (a new one has an id no saved Snippet has). */
  editing: Snippet | null;
  /** Waiting for its variables before it is typed into `paneId`; `ctx` is the Pane's values when
   * it was run, so the form shows and the text uses the same ones even if the Pane's change. */
  running: { snippet: Snippet; paneId: string; ctx: Context } | null;
  save: (list: Snippet[]) => Promise<boolean>;
  edit: (s: Snippet | null) => void;
  run: (s: Snippet, paneId?: string) => void;
  finish: (answers: Record<string, string> | null) => void;
};

export const newSnippet = (body = ""): Snippet => ({ id: crypto.randomUUID(), name: "", body, tags: [], profiles: [], run: false, pinned: true });

/** What the Pane fills by itself (snippets/model.ts checks each value before typing it). */
export function paneContext(paneId: string): Context {
  const s = useStore.getState();
  const p = s.paneProfiles[paneId];
  const cwd = s.panes[paneId]?.cwd ?? undefined;
  return p ? { "profile.host": p.host, "profile.user": p.user, "profile.port": String(p.port), "profile.name": p.name, cwd } : { cwd };
}

const activePane = () => {
  const s = useStore.getState();
  const tab = s.tabs.find((t) => t.id === s.activeTab);
  return tab?.kind === "terminal" ? tab.activePane : null;
};

function type(snippet: Snippet, paneId: string, ctx: Context, answers: Record<string, string>) {
  getHost(paneId)?.paste(fill(snippet.body, answers, ctx), false, { enter: snippet.run });
}

export const useSnippets = create<Snippets>((set, get) => ({
  list: null,
  error: null,
  editing: null,
  running: null,

  async save(list) {
    try {
      await snippetsSave(list);
      set({ list, error: null });
      return true;
    } catch (e) {
      set({ error: String(e) });
      return false;
    }
  },

  edit: (editing) => set({ editing }),

  run(snippet, paneId) {
    const id = paneId ?? activePane();
    if (!id) return;
    const ctx = paneContext(id);
    if (asks(snippet.body, ctx).length) set({ running: { snippet, paneId: id, ctx } });
    else type(snippet, id, ctx, {});
  },

  finish(answers) {
    const r = get().running;
    set({ running: null });
    if (r && answers) type(r.snippet, r.paneId, r.ctx, answers);
    else if (r) getHost(r.paneId)?.focus();
  },
}));

/** Load on unlock, forget on lock. */
export function startSnippets() {
  useStore.subscribe((s, prev) => {
    const open = !!s.vault?.unlocked;
    if (open === !!prev.vault?.unlocked) return;
    if (!open) return useSnippets.setState({ list: null, editing: null, running: null });
    snippetsList()
      .then((list) => useSnippets.setState({ list, error: null }))
      .catch((e) => useSnippets.setState({ error: String(e) }));
  });
}
