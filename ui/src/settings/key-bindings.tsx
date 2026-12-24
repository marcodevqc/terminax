// Settings > Keyboard (M6-09): every shortcut, rebound by pressing the new keys or cleared, and
// Snippets put on keys. Conflicts must be settled before saving; keys a shell needs warn first.

import { useEffect, useMemo, useState } from "react";
import { Button } from "@/components/ui/button";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { useSnippets } from "@/snippets/store";
import { useStore } from "@/store";
import { chordOf, conflicts, display, normal, shellRisk } from "@/workspace/keymap";
import { recording, SHORTCUTS } from "@/workspace/shortcuts";

type RowId = `s:${string}` | `n:${string}`;
type Row = { id: RowId; name: string; keys: string; fallback: string | null };

export function Keyboard() {
  const saved = useStore((s) => s.config.keys.bindings);
  const snippets = useSnippets((s) => s.list);
  const initial = useMemo(() => {
    const d: Record<RowId, string> = {};
    for (const s of SHORTCUTS) d[`s:${s.id}`] = saved[s.id] ?? s.keys;
    for (const n of snippets ?? []) if (n.keys) d[`n:${n.id}`] = n.keys;
    return d;
  }, [saved, snippets]);
  const [draft, setDraft] = useState(initial);
  useEffect(() => setDraft(initial), [initial]);
  const [listening, setListening] = useState<RowId | null>(null);
  const [risky, setRisky] = useState<{ id: RowId; chord: string; why: string } | null>(null);
  const [error, setError] = useState<string | null>(null);

  const rows: Row[] = [
    ...SHORTCUTS.map((s) => ({ id: `s:${s.id}` as RowId, name: s.label, keys: draft[`s:${s.id}`] ?? "", fallback: s.keys })),
    ...(snippets ?? []).filter((n) => `n:${n.id}` in draft).map((n) => ({ id: `n:${n.id}` as RowId, name: `Snippet: ${n.name}`, keys: draft[`n:${n.id}`] ?? "", fallback: null })),
  ];
  const clash = conflicts(rows.map((r) => ({ name: r.name, keys: r.keys })));
  const clashOf = (r: Row) => (r.keys ? clash.get(normal(r.keys))?.filter((n) => n !== r.name) : undefined);
  const dirty = JSON.stringify(draft) !== JSON.stringify(initial);
  const put = (id: RowId, keys: string) => setDraft((d) => ({ ...d, [id]: keys }));

  // While listening, every key goes here: the global shortcuts stand aside (recording.on).
  useEffect(() => {
    if (!listening) return;
    recording.on = true;
    const onKey = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape" && !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey) return setListening(null);
      const chord = chordOf(e);
      if (!chord) return;
      setListening(null);
      const why = shellRisk(chord);
      if (why) setRisky({ id: listening, chord, why });
      else put(listening, chord);
    };
    window.addEventListener("keydown", onKey, true);
    return () => {
      recording.on = false;
      window.removeEventListener("keydown", onKey, true);
    };
  }, [listening]);

  const save = async () => {
    setError(null);
    const bindings: Record<string, string> = {};
    for (const s of SHORTCUTS) {
      const k = draft[`s:${s.id}`] ?? s.keys;
      if (k !== s.keys) bindings[s.id] = k;
    }
    useStore.getState().updateConfig((c) => void (c.keys.bindings = bindings));
    const list = useSnippets.getState().list;
    if (!list) return;
    const next = list.map((n) => ({ ...n, keys: draft[`n:${n.id}`] || null }));
    if (JSON.stringify(next) !== JSON.stringify(list) && !(await useSnippets.getState().save(next))) setError(useSnippets.getState().error ?? "Snippets not saved");
  };

  const unbound = (snippets ?? []).filter((n) => !(`n:${n.id}` in draft));

  return (
    <section aria-labelledby="s-keys" className="grid gap-[var(--space-sm)]">
      <div className="grid gap-[var(--space-3xs)]">
        <h2 id="s-keys" className="text-[length:var(--text-lg)] font-semibold tracking-[var(--tracking-display)] text-foreground">
          Keyboard
        </h2>
        <p className="text-muted-foreground">Choose Change and press the new keys. Ctrl+C, Ctrl+D and other keys a shell needs warn before you take them.</p>
      </div>
      <table className="w-full border-collapse">
        <thead>
          <tr className="text-left text-muted-foreground">
            <th scope="col" className="border-b border-border py-[var(--space-xs)] font-normal">
              Action
            </th>
            <th scope="col" className="border-b border-border py-[var(--space-xs)] text-right font-normal">
              Keys
            </th>
          </tr>
        </thead>
        <tbody>
          {rows.map((r) => {
            const others = clashOf(r);
            const changed = r.fallback !== null && r.keys !== r.fallback;
            return (
              <tr key={r.id} className={others ? "bg-[color-mix(in_oklab,var(--color-error)_10%,transparent)]" : undefined}>
                <td className="border-b border-border py-[var(--space-xs)] pr-[var(--space-sm)] text-foreground">
                  {r.name}
                  {others && (
                    <span id={`${r.id}-clash`} className="block text-[var(--color-error)]">
                      Also on {others.join(", ")}
                    </span>
                  )}
                  {risky?.id === r.id && (
                    <span role="alert" className="mt-[var(--space-3xs)] flex flex-wrap items-center gap-[var(--space-2xs)] text-foreground">
                      {display(risky.chord)}: {risky.why}
                      <Button size="sm" variant="outline" className="h-6 px-2" onClick={() => (put(r.id, risky.chord), setRisky(null))}>
                        Use it anyway
                      </Button>
                      <Button size="sm" variant="ghost" className="h-6 px-2" onClick={() => setRisky(null)}>
                        Cancel
                      </Button>
                    </span>
                  )}
                </td>
                <td className="border-b border-border py-[var(--space-xs)] text-right whitespace-nowrap">
                  <span className="inline-flex items-center gap-[var(--space-3xs)]">
                    <Button
                      size="sm"
                      variant={listening === r.id ? "default" : "outline"}
                      className="h-7 min-w-[9rem] justify-center font-mono text-xs"
                      aria-describedby={others ? `${r.id}-clash` : undefined}
                      aria-label={listening === r.id ? `Press the new keys for ${r.name}, or Escape` : `Change keys for ${r.name}, now ${r.keys ? display(r.keys) : "none"}`}
                      onClick={() => (setRisky(null), setListening(listening === r.id ? null : r.id))}
                    >
                      {listening === r.id ? "Press keys…" : r.keys ? display(r.keys) : "None"}
                    </Button>
                    <Button size="sm" variant="ghost" className="h-7 px-2" disabled={!r.keys} onClick={() => put(r.id, "")} aria-label={`Clear keys for ${r.name}`}>
                      Clear
                    </Button>
                    {r.fallback !== null && (
                      <Button size="sm" variant="ghost" className={`h-7 px-2 ${changed ? "" : "invisible"}`} disabled={!changed} onClick={() => put(r.id, r.fallback!)} aria-label={`Reset keys for ${r.name} to ${display(r.fallback)}`}>
                        Reset
                      </Button>
                    )}
                  </span>
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
      {!!unbound.length && (
        <div className="flex items-center gap-[var(--space-sm)]">
          <span className="text-muted-foreground">Put a Snippet on keys, to type its text or run it:</span>
          <Select
            value=""
            onValueChange={(id) => {
              put(`n:${id}`, "");
              setListening(`n:${id}`);
            }}
          >
            <SelectTrigger className="w-56" aria-label="Snippet to put on keys">
              <SelectValue placeholder="Choose a Snippet" />
            </SelectTrigger>
            <SelectContent>
              {unbound.map((n) => (
                <SelectItem key={n.id} value={n.id}>
                  {n.name}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
      )}
      {snippets === null && <p className="text-muted-foreground">Unlock the Vault to put Snippets on keys.</p>}
      {error && (
        <p role="alert" className="text-[var(--color-error)]">
          {error}
        </p>
      )}
      <div className="flex items-center justify-end gap-[var(--space-xs)]">
        {clash.size > 0 && <span className="text-[var(--color-error)]">Settle the keys marked above to save.</span>}
        <Button variant="outline" disabled={!dirty} onClick={() => setDraft(initial)}>
          Undo changes
        </Button>
        <Button disabled={!dirty || clash.size > 0} onClick={() => void save()}>
          Save keys
        </Button>
      </div>
    </section>
  );
}
