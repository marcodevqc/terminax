import { useEffect, useMemo, useState } from "react";
import { Command, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList, CommandShortcut } from "@/components/ui/command";
import { useStore } from "@/store";
import { activePane, keysOf, SHORTCUTS } from "./shortcuts";
import { display } from "./keymap";
import { rank, type Entry } from "./palette";
import { isFtp, protocolTag } from "@/profiles/model";
import { ADD_FORWARD } from "./forwards-popover";
import { offered } from "@/snippets/model";
import { newSnippet, useSnippets } from "@/snippets/store";

/** Characters of `text` at `hits` are shown as matched. */
function Marked({ text, hits, className }: { text: string; hits: number[]; className?: string }) {
  if (!hits.length) return <span className={className}>{text}</span>;
  const at = new Set(hits);
  const parts: { s: string; on: boolean }[] = [];
  for (let i = 0; i < text.length; i++) {
    const on = at.has(i);
    const last = parts[parts.length - 1];
    if (last && last.on === on) last.s += text[i];
    else parts.push({ s: text[i]!, on });
  }
  return (
    <span className={className}>
      {parts.map((p, i) =>
        p.on ? (
          <mark key={i} className="bg-transparent font-semibold text-[var(--color-accent)]">
            {p.s}
          </mark>
        ) : (
          p.s
        ),
      )}
    </span>
  );
}

// The item's unused check icon would split the row; hidden! because base.css's unlayered
// `svg { display: block }` beats the item's own (layered) rule for it.
const hideCheck = "[&>svg:last-child]:hidden!";

/** Focus the Pane that is active now: the one the palette came from, or one an action opened. */
const refocus = () =>
  requestAnimationFrame(() => {
    // An action that opened a dialog keeps the focus it took.
    if (document.activeElement === document.body || !document.activeElement) activePane()?.focus();
  });

function useEntries(): Entry[] {
  const profiles = useStore((s) => s.profiles);
  const themes = useStore((s) => s.themes);
  const current = useStore((s) => s.config.appearance.theme);
  const snippets = useSnippets((s) => s.list);
  // The Pane the palette came from: its Profile picks the Snippets offered.
  const paneProfile = useStore((s) => {
    const tab = s.tabs.find((t) => t.id === s.activeTab);
    return tab?.kind === "terminal" ? (s.paneProfiles[tab.activePane]?.id ?? null) : undefined;
  });
  const bindings = useStore((s) => s.config.keys.bindings);
  return useMemo(() => {
    const st = () => useStore.getState();
    const actions: Entry[] = [
      { id: "action:new-local", kind: "action", label: "New local shell", run: () => st().openProfile(null, false) },
      // The shortcut table, as Settings shows it; the palette's own entry would only close it.
      ...SHORTCUTS.filter((s) => s.id !== "palette").map((s): Entry => ({ id: `action:${s.id}`, kind: "action", label: s.label, keys: display(keysOf(s, bindings)) || undefined, run: s.run })),
      { id: "action:vault", kind: "action", label: "Open the Vault", run: () => st().openVault() },
      { id: "action:import", kind: "action", label: "Import Profiles from PuTTY, ssh config or MobaXterm…", run: () => st().setImporting(true) },
      { id: "action:broadcast-pane", kind: "action", label: "Broadcast Input to this Pane, or stop", run: () => st().toggleBroadcast() },
      { id: "action:quick", kind: "action", label: "Burner quick connect…", run: () => st().setQuick(true) },
      { id: "action:add-forward", kind: "action", label: "Add port forward to this Session…", run: () => window.dispatchEvent(new CustomEvent(ADD_FORWARD)) },
      ...(snippets
        ? [
            { id: "action:new-snippet", kind: "action", label: "New Snippet…", run: () => useSnippets.getState().edit(newSnippet()) } satisfies Entry,
            { id: "action:snippet-bar", kind: "action", label: "Show or hide the Snippet bar", run: () => st().updateConfig((c) => void (c.appearance.snippet_bar = !c.appearance.snippet_bar)) } satisfies Entry,
          ]
        : []),
    ];
    const snippetEntries =
      snippets && paneProfile !== undefined
        ? offered(snippets, paneProfile).map((s): Entry => ({ id: `snippet:${s.id}`, kind: "snippet", label: s.name, detail: s.body.split("\n")[0], keys: s.keys ? display(s.keys) : undefined, run: () => useSnippets.getState().run(s) }))
        : [];
    const profileEntries = (profiles ?? []).map(
      (p): Entry => ({
        id: `profile:${p.id}`,
        kind: "profile",
        label: p.name,
        detail: `${p.protocol && p.protocol !== "ssh" ? `${protocolTag(p.protocol)}://` : ""}${p.user ? `${p.user}@` : ""}${p.host}:${p.port}`,
        color: p.color,
        run: () => st().openProfile(p.id, false),
      }),
    );
    // Found by typing a Profile's name; never listed in full.
    const variants = (profiles ?? []).flatMap((p): Entry[] => {
      const detail = `${p.user ? `${p.user}@` : ""}${p.host}:${p.port}`;
      const tor: Entry[] = isFtp(p.protocol ?? "ssh") || p.route?.kind === "tor" ? [] : [{ id: `variant:tor:${p.id}`, kind: "variant", label: `${p.name} through Tor`, detail, color: p.color, run: () => st().openProfile(p.id, false, { torOnce: true }) }];
      return [...tor, { id: `variant:burner:${p.id}`, kind: "variant", label: `${p.name} as Burner`, detail, color: p.color, run: () => st().openProfile(p.id, false, { burner: true }) }];
    });
    const themeEntries = themes.map(
      (t): Entry => ({
        id: `theme:${t.id}`,
        kind: "theme",
        label: `Theme: ${t.name}${t.id === current ? " (current)" : ""}`,
        run: () => st().updateConfig((c) => void (c.appearance.theme = t.id)),
      }),
    );
    return [...profileEntries, ...snippetEntries, ...actions, ...variants, ...themeEntries];
  }, [profiles, themes, current, snippets, paneProfile, bindings]);
}

function Palette() {
  const entries = useEntries();
  const recent = useStore((s) => s.recent);
  const recentIds = useMemo(() => recent.map((id) => `profile:${id}`), [recent]);
  const [query, setQuery] = useState("");
  const { groups, more } = useMemo(() => rank(entries, query, recentIds), [entries, query, recentIds]);
  const first = groups[0]?.items[0]?.entry.id ?? "";
  const [selected, setSelected] = useState(first);
  // A new query selects its best match.
  useEffect(() => setSelected(first), [first, query]);

  const close = () => {
    useStore.getState().setPalette(false);
    refocus();
  };
  const run = (e: Entry) => {
    close();
    e.run();
  };

  // Not a Radix Dialog: its scroll lock injects a stylesheet and aria-hides the page, and with
  // 500 sidebar rows that restyle alone took ~35 ms per opening. One input owns focus here, so
  // the trap is just keeping Tab in place.
  return (
    <div className="fixed inset-0 z-50 bg-black/40" onMouseDown={(e) => e.target === e.currentTarget && close()}>
      <div
        role="dialog"
        aria-modal="true"
        aria-label="Command palette"
        aria-describedby="palette-help"
        // Clicks run rows without taking focus from the input, so the keyboard keeps working.
        onMouseDown={(e) => e.target instanceof HTMLInputElement || e.preventDefault()}
        className="mx-auto mt-[16vh] w-[min(38rem,calc(100%-2rem))] overflow-hidden rounded-xl bg-popover text-popover-foreground shadow-[var(--shadow-card)] ring-1 ring-foreground/10"
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            close();
          } else if (e.key === "Tab") e.preventDefault();
        }}
      >
        <p id="palette-help" className="sr-only">
          Search Profiles, Snippets, actions and themes. Enter runs the selected one; Escape goes back to the Pane.
        </p>
        <Command shouldFilter={false} value={selected} onValueChange={setSelected} loop className="rounded-none! p-0">
          <CommandInput autoFocus value={query} onValueChange={setQuery} placeholder="Search Profiles, Snippets, actions, themes…" className="text-[length:var(--text-md)] outline-none!" />
          <CommandList className="max-h-[min(60vh,30rem)] p-1">
            <CommandEmpty className="py-[var(--space-lg)] text-center text-muted-foreground">Nothing matches “{query.trim()}”.</CommandEmpty>
            {groups.map((g) => (
              <CommandGroup key={g.heading} heading={g.heading}>
                {g.items.map(({ entry: e, hits, detailHits }) => (
                  <CommandItem key={e.id} value={e.id} onSelect={() => run(e)} className={`gap-[var(--space-xs)] ${hideCheck}`}>
                    {(e.kind === "profile" || e.kind === "variant") && (
                      <span aria-hidden className="size-2 shrink-0 rounded-full" style={{ background: e.color ?? "transparent", boxShadow: e.color ? undefined : "inset 0 0 0 1px var(--color-rule)" }} />
                    )}
                    <Marked text={e.label} hits={hits} className="truncate text-foreground" />
                    {e.detail && <Marked text={e.detail} hits={detailHits} className="min-w-0 truncate font-mono text-[length:var(--text-xs)] text-muted-foreground" />}
                    {e.keys && (
                      <CommandShortcut className="shrink-0 tracking-normal">
                        <kbd className="rounded-[var(--radius-sm)] border border-border px-1.5 font-mono">{e.keys}</kbd>
                      </CommandShortcut>
                    )}
                  </CommandItem>
                ))}
              </CommandGroup>
            ))}
            {more > 0 && <p className="px-2 py-1.5 text-muted-foreground">Type to search {more} more Profiles.</p>}
          </CommandList>
          <div aria-hidden className="flex gap-[var(--space-md)] border-t border-border px-3 py-1.5 text-[length:var(--text-xs)] text-muted-foreground">
            <span>↑↓ choose</span>
            <span>Enter run</span>
            <span>Esc back to the Pane</span>
          </div>
        </Command>
      </div>
    </div>
  );
}

/** Ctrl+Shift+P: one list of Profiles, actions and themes. Mounted only while open, so each
 * opening starts with an empty query. */
export function CommandPalette() {
  const open = useStore((s) => s.palette);
  return open ? <Palette /> : null;
}
