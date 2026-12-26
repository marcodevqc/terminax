// The compose pane's history (M6-03): what was sent this run, in memory only, never saved and
// never for a Burner Pane. Pure, so it is tested without React.

export const HISTORY = 50;

/** `history` with `text` in front (once), unless it is blank or went to a Burner Pane. */
export function remember(history: string[], text: string, burner: boolean): string[] {
  if (burner || !text.trim()) return history;
  return [text, ...history.filter((t) => t !== text)].slice(0, HISTORY);
}

/** The history index after moving `by` (1 older, -1 newer); -1 is the draft being written. */
export const step = (at: number, by: number, length: number): number => Math.max(-1, Math.min(length - 1, at + by));

/** Where Ctrl+Enter sends: every Broadcast Pane when `toAll` is chosen and the active Pane is
 * one of several broadcasting ones; otherwise the active Pane alone (`solo`). */
export function target(toAll: boolean, active: string, chosen: string[]): { solo: boolean; panes: number } {
  const all = toAll && chosen.includes(active) && chosen.length > 1;
  return all ? { solo: false, panes: chosen.length } : { solo: true, panes: 1 };
}
