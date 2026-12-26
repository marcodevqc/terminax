// What the command palette lists, and in what order. Pure, so it is tested without React.

import { fuzzy } from "@/lib/fuzzy";

export type Entry = {
  /** Unique across kinds, e.g. `profile:<id>`. */
  id: string;
  /** `variant`: a Profile opened another way (through Tor, as a Burner); listed only once typed for.
   * `snippet`: a Snippet offered in the active Pane (M6-02). */
  kind: "profile" | "action" | "theme" | "variant" | "snippet";
  label: string;
  /** Profiles: `user@host:port`. */
  detail?: string;
  keys?: string;
  color?: string | null;
  run: () => void;
};

export type Ranked = { entry: Entry; hits: number[]; detailHits: number[] };
export type Group = { heading: string; items: Ranked[] };

/** Rows shown at most, so 500 Profiles still open at once; the rest are found by typing. */
export const LIMIT = 50;
const RECENT_SHOWN = 5;

const plain = (entry: Entry): Ranked => ({ entry, hits: [], detailHits: [] });

/**
 * Empty query: recent Profiles, Snippets, actions, other Profiles (alphabetical), themes. Otherwise one
 * list by match score, recent Profiles lifted. `recent` holds entry ids, most recent first.
 * `more` counts Profiles left out by the limit.
 */
export function rank(entries: Entry[], query: string, recent: string[]): { groups: Group[]; more: number } {
  const recency = new Map(recent.map((id, i) => [id, i]));
  if (!query.trim()) {
    const byId = new Map(entries.map((e) => [e.id, e]));
    const recents = recent.flatMap((id) => byId.get(id) ?? []).slice(0, RECENT_SHOWN);
    const shown = new Set(recents.map((e) => e.id));
    const profiles = entries.filter((e) => e.kind === "profile" && !shown.has(e.id)).sort((a, b) => a.label.localeCompare(b.label));
    const groups: Group[] = [
      { heading: "Recent", items: recents.map(plain) },
      { heading: "Snippets", items: entries.filter((e) => e.kind === "snippet").map(plain) },
      { heading: "Actions", items: entries.filter((e) => e.kind === "action").map(plain) },
      { heading: "Profiles", items: profiles.slice(0, LIMIT).map(plain) },
      { heading: "Themes", items: entries.filter((e) => e.kind === "theme").map(plain) },
    ];
    return { groups: groups.filter((g) => g.items.length), more: Math.max(0, profiles.length - LIMIT) };
  }
  const scored: (Ranked & { score: number })[] = [];
  for (const entry of entries) {
    const label = fuzzy(query, entry.label);
    const detail = entry.detail ? fuzzy(query, entry.detail) : null;
    if (!label && !detail) continue;
    // A label match counts a little more than the same match in the host.
    const useLabel = label !== null && (detail === null || label.score >= detail.score * 0.9);
    const at = recency.get(entry.id);
    const lift = at === undefined ? 0 : 6 + Math.max(0, RECENT_SHOWN - at);
    scored.push({
      entry,
      hits: useLabel ? label.hits : [],
      detailHits: useLabel ? [] : detail!.hits,
      // A variant ranks just under its Profile.
      score: ((useLabel ? label.score : detail!.score * 0.9) + lift) * (entry.kind === "variant" ? 0.95 : 1),
    });
  }
  scored.sort((a, b) => b.score - a.score || a.entry.label.localeCompare(b.entry.label));
  const profiles = scored.filter((r) => r.entry.kind === "profile").length;
  const items = scored.slice(0, LIMIT);
  const shownProfiles = items.filter((r) => r.entry.kind === "profile").length;
  return { groups: items.length ? [{ heading: "Results", items }] : [], more: profiles - shownProfiles };
}
