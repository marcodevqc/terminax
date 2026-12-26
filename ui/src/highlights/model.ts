// Highlight rules and triggers (M6-04): their types, the built-in set, and the pure parts of
// matching. Patterns only ever run in the worker (matcher.worker.ts), never on the main thread.

export type Style = "text" | "background";
export type Pattern = { pattern: string; regex: boolean; ignoreCase: boolean };
export type Highlight = Pattern & { id: string; color: string; style: Style; profiles: string[]; enabled: boolean };
export type Action = { kind: "notify" } | { kind: "bell" } | { kind: "send"; text: string; enter: boolean };
export type Trigger = Pattern & { id: string; name: string; action: Action; profiles: string[]; allowed: string[]; enabled: boolean };
export type Rules = { highlights: Highlight[]; triggers: Trigger[] };

/** A pattern as the worker gets it. */
export type Compiled = { id: string; source: string; flags: string };
/** `rule` matched `line` (an index into the batch) from `start` to `end` (string offsets). */
export type Hit = { rule: string; line: number; start: number; end: number };

/** Long lines are matched on their first part only, so one huge line costs a bounded time. */
export const MAX_LINE = 4096;
/** Rows walked back to find where a wrapped line starts. */
export const MAX_WRAP = 256;
const MAX_HITS = 64;

const builtin = (id: string, pattern: string, color: string, ignoreCase = false): Highlight => ({ id, pattern, regex: true, ignoreCase, color, style: "text", profiles: [], enabled: true });

/** Switched on in Settings; ids start with "builtin-" so no saved rule can take them. */
export const BUILTIN: Highlight[] = [
  builtin("builtin-error", "\\b(?:error|errors|fail|failed|failure|fatal|panic|denied|refused)\\b", "#ff6b6b", true),
  builtin("builtin-warning", "\\b(?:warn|warning|warnings|deprecated)\\b", "#ffb547", true),
  builtin("builtin-ip", "\\b(?:(?:25[0-5]|2[0-4]\\d|1?\\d?\\d)\\.){3}(?:25[0-5]|2[0-4]\\d|1?\\d?\\d)\\b|\\b(?:[0-9a-f]{1,4}:){7}[0-9a-f]{1,4}\\b", "#5fd7ff", true),
  builtin("builtin-uuid", "\\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\\b", "#c792ea", true),
];

export function compile(p: Pattern): { source: string; flags: string } {
  return { source: p.regex ? p.pattern : p.pattern.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), flags: p.ignoreCase ? "gi" : "g" };
}

/** Why the pattern does not compile, or null. Compiling is safe on the main thread; matching is not. */
export function check(p: Pattern): string | null {
  if (!p.pattern) return "Write a pattern.";
  const { source, flags } = compile(p);
  try {
    new RegExp(source, flags);
    return null;
  } catch (e) {
    return e instanceof Error ? e.message : String(e);
  }
}

/** Every match of every rule in every line. `announce` names each rule before it runs, so a
 * rule that never finishes is known by the last name announced. */
export function runBatch(rules: Compiled[], lines: string[], announce: (id: string) => void): Hit[] {
  const hits: Hit[] = [];
  for (const r of rules) {
    announce(r.id);
    let re: RegExp;
    try {
      re = new RegExp(r.source, r.flags.includes("g") ? r.flags : r.flags + "g");
    } catch {
      continue;
    }
    lines.forEach((text, line) => {
      let n = 0;
      for (const m of text.slice(0, MAX_LINE).matchAll(re)) {
        if (!m[0]) continue; // an empty match marks nothing
        hits.push({ rule: r.id, line, start: m.index, end: m.index + m[0].length });
        if (++n >= MAX_HITS) break;
      }
    });
  }
  return hits;
}

/** A buffer row: its text, and whether it continues the row above (a wrapped line). */
export type Row = { text: string; wrapped: boolean };

/**
 * The finished lines from row `from` (the start of a line) up to the line the cursor is on,
 * which is still being written; `next` is where that line starts, to read from next time.
 * A line cut between two chunks of output is read once, when it is finished.
 */
export function completeLines(row: (i: number) => Row | undefined, from: number, cursor: number): { lines: string[]; next: number } {
  let next = cursor;
  while (next > from && cursor - next < MAX_WRAP && row(next)?.wrapped) next--;
  // shortcut: a line still being written over MAX_WRAP rows or more is read in pieces.
  if (cursor - next >= MAX_WRAP && row(next)?.wrapped) next = cursor;
  const lines: string[] = [];
  for (let i = from; i < next; i++) {
    const r = row(i);
    if (!r) continue;
    if (r.wrapped && lines.length) lines[lines.length - 1] = (lines[lines.length - 1]! + r.text).slice(0, MAX_LINE);
    else lines.push(r.text.slice(0, MAX_LINE));
  }
  return { lines, next };
}

/** The rules for a Pane: enabled, and global or for its Profile. */
export const applies = <T extends { profiles: string[]; enabled: boolean }>(all: T[], profile: string | null): T[] =>
  all.filter((r) => r.enabled && (r.profiles.length === 0 || (profile !== null && r.profiles.includes(profile))));

/** The cells a match covers, one run per row. */
export function segments(cells: { x: number; y: number; w: number }[], start: number, end: number): { x: number; y: number; width: number }[] {
  const out: { x: number; y: number; width: number }[] = [];
  for (let i = start; i < end && i < cells.length; i++) {
    const c = cells[i]!;
    const last = out[out.length - 1];
    if (last && last.y === c.y) last.width = c.x + c.w - last.x;
    else out.push({ x: c.x, y: c.y, width: c.w });
  }
  return out;
}
