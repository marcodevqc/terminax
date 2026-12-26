// The Snippets manager in the Vault Tab (M6-02): list, filter by name or tag, edit, reorder.

import { useState } from "react";
import { ArrowDown, ArrowUp, Pencil, Pin, Plus } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useStore } from "@/store";
import { newSnippet, useSnippets } from "./store";

export function SnippetsPanel() {
  const list = useSnippets((s) => s.list);
  const error = useSnippets((s) => s.error);
  const profiles = useStore((s) => s.profiles) ?? [];
  const [filter, setFilter] = useState("");
  if (!list) return null;
  const q = filter.trim().toLowerCase();
  const shown = list.filter((s) => !q || s.name.toLowerCase().includes(q) || s.tags.some((t) => t.toLowerCase().includes(q)));
  const scope = (ids: string[]) => (ids.length ? ids.map((id) => profiles.find((p) => p.id === id)?.name ?? "a deleted Profile").join(", ") : "every Pane");
  const move = (i: number, by: number) => {
    const next = [...list];
    next.splice(i + by, 0, ...next.splice(i, 1));
    void useSnippets.getState().save(next);
  };

  return (
    <section aria-labelledby="snippets-heading" className="grid gap-[var(--space-md)] border-t border-border pt-[var(--space-lg)]">
      <div className="flex flex-wrap items-end justify-between gap-[var(--space-sm)]">
        <div className="grid gap-[var(--space-3xs)]">
          <h2 id="snippets-heading" className="text-[length:var(--text-lg)] font-semibold text-foreground">
            Snippets
          </h2>
          <p className="max-w-[60ch] text-muted-foreground">Saved commands, typed into a Pane from the palette or the button bar. Variables are asked for when one runs.</p>
        </div>
        <Button size="sm" onClick={() => useSnippets.getState().edit(newSnippet())}>
          <Plus aria-hidden /> New Snippet
        </Button>
      </div>
      {list.length > 6 && <Input type="search" aria-label="Filter Snippets" placeholder="Filter by name or tag" value={filter} onChange={(e) => setFilter(e.target.value)} className="h-9 max-w-[20rem]" />}
      {error && (
        <p role="alert" className="text-[var(--color-error)]">
          {error}
        </p>
      )}
      {!list.length && <p className="text-muted-foreground">No Snippets yet. Select text in a terminal and choose “New Snippet from selection”, or start one here.</p>}
      <ul className="m-0 grid list-none p-0">
        {shown.map((s) => {
          const i = list.indexOf(s);
          return (
            <li key={s.id} className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-[var(--space-sm)] border-b border-border py-[var(--space-xs)]">
              <div className="grid min-w-0 gap-[var(--space-3xs)]">
                <span className="flex items-center gap-[var(--space-xs)] font-semibold text-foreground">
                  {s.pinned && <Pin className="size-3.5 text-[var(--color-accent)]" aria-label="On the button bar" />}
                  {s.name}
                  {s.run && <span className="font-normal text-muted-foreground">runs</span>}
                </span>
                <code className="truncate font-mono text-[length:var(--text-sm)] text-[var(--color-ink-2)]">{s.body.split("\n")[0]}</code>
                <span className="text-muted-foreground">
                  In {scope(s.profiles)}
                  {s.tags.length ? ` · ${s.tags.join(", ")}` : ""}
                </span>
              </div>
              <div className="flex gap-[var(--space-3xs)]">
                {!q && (
                  <>
                    <Button size="icon" variant="ghost" disabled={i === 0} onClick={() => move(i, -1)} aria-label={`Move ${s.name} up`}>
                      <ArrowUp aria-hidden />
                    </Button>
                    <Button size="icon" variant="ghost" disabled={i === list.length - 1} onClick={() => move(i, 1)} aria-label={`Move ${s.name} down`}>
                      <ArrowDown aria-hidden />
                    </Button>
                  </>
                )}
                <Button size="icon" variant="ghost" onClick={() => useSnippets.getState().edit(s)} aria-label={`Edit ${s.name}`}>
                  <Pencil aria-hidden />
                </Button>
              </div>
            </li>
          );
        })}
      </ul>
    </section>
  );
}
