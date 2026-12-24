// The Snippet button bar (M6-02): pinned Snippets for the active Pane, under the Tab strip. Off
// by default (Settings, or the palette). Reorder by dragging, or with Alt+Left/Right on a button.

import { useRef, useState } from "react";
import { Plus } from "lucide-react";
import { useStore } from "@/store";
import { getHost } from "@/terminal/host";
import { movePinned, offered, type Snippet } from "./model";
import { newSnippet, useSnippets } from "./store";

export function SnippetBar() {
  const on = useStore((s) => s.config.appearance.snippet_bar);
  const tab = useStore((s) => s.tabs.find((t) => t.id === s.activeTab));
  const paneId = tab?.kind === "terminal" ? tab.activePane : null;
  const profile = useStore((s) => (paneId ? (s.paneProfiles[paneId]?.id ?? null) : null));
  const list = useSnippets((s) => s.list);
  const [said, setSaid] = useState("");
  const drag = useRef<string | null>(null);
  if (!on || !paneId || !list) return null;
  const shown = offered(list, profile).filter((s) => s.pinned);

  const move = (id: string, by: number) => {
    const next = movePinned(list, shown, id, by);
    if (next === list) return;
    void useSnippets.getState().save(next);
    const name = list.find((s) => s.id === id)?.name;
    setSaid(`${name} moved ${by < 0 ? "left" : "right"}`);
  };
  const run = (s: Snippet) => {
    useSnippets.getState().run(s, paneId);
    if (!s.body.includes("{{")) getHost(paneId)?.focus();
  };

  return (
    <div role="toolbar" aria-label="Snippets" className="flex h-8 shrink-0 items-center gap-[var(--space-3xs)] overflow-x-auto border-b border-border bg-card px-[var(--space-xs)]">
      {shown.map((s) => (
        <button
          key={s.id}
          type="button"
          draggable
          title={s.body.length > 200 ? s.body.slice(0, 200) + "…" : s.body}
          onClick={() => run(s)}
          onKeyDown={(e) => {
            if (e.altKey && (e.key === "ArrowLeft" || e.key === "ArrowRight")) {
              e.preventDefault();
              move(s.id, e.key === "ArrowLeft" ? -1 : 1);
            }
          }}
          onDragStart={(e) => ((drag.current = s.id), (e.dataTransfer.effectAllowed = "move"))}
          onDragOver={(e) => e.preventDefault()}
          onDrop={(e) => {
            e.preventDefault();
            const from = drag.current;
            drag.current = null;
            if (!from || from === s.id) return;
            const by = shown.findIndex((x) => x.id === s.id) - shown.findIndex((x) => x.id === from);
            move(from, by);
          }}
          aria-keyshortcuts="Alt+ArrowLeft Alt+ArrowRight"
          aria-description={`${s.run ? "Runs" : "Types"} ${s.name}. Alt+Left or Right moves it.`}
          className="h-6 shrink-0 rounded-[var(--radius-sm)] px-[var(--space-xs)] text-[length:var(--text-sm)] whitespace-nowrap text-foreground hover:bg-secondary focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-[var(--color-focus)]"
        >
          {s.name}
        </button>
      ))}
      <button
        type="button"
        aria-label="New Snippet"
        title="New Snippet"
        onClick={() => useSnippets.getState().edit(newSnippet())}
        className="grid size-6 shrink-0 place-items-center rounded-[var(--radius-sm)] text-muted-foreground hover:bg-secondary hover:text-foreground focus-visible:outline-2 focus-visible:outline-[var(--color-focus)]"
      >
        <Plus className="size-4" aria-hidden />
      </button>
      {shown.length === 0 && <span className="text-muted-foreground">Pin a Snippet to show it here.</span>}
      <span aria-live="polite" className="sr-only">
        {said}
      </span>
    </div>
  );
}
