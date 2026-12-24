// Broadcast Input (M5-06): typing in one chosen Pane of a Tab goes to every chosen Pane. Pure, so
// it is tested without React; the store keeps each Tab's chosen Pane ids.

/** Choose a Pane, or leave it out again. */
export const toggle = (chosen: string[], id: string): string[] => (chosen.includes(id) ? chosen.filter((x) => x !== id) : [...chosen, id]);

/** Every Pane of the Tab, or none when all of them already are. */
export const toggleAll = (chosen: string[], ids: string[]): string[] => (ids.every((id) => chosen.includes(id)) ? [] : [...ids]);

/** The chosen Panes still in the Tab. */
export const shown = (chosen: string[], ids: string[]): string[] => chosen.filter((id) => ids.includes(id));

/**
 * Where input typed in `from` goes besides `from` itself: the other chosen Panes that can take
 * input now (`live`: a running terminal Session, never an FTP Pane or an ended one). Nothing
 * when `from` is not chosen.
 */
export function others(chosen: string[], ids: string[], from: string, live: (id: string) => boolean): string[] {
  if (!chosen.includes(from)) return [];
  return shown(chosen, ids).filter((id) => id !== from && live(id));
}

/** What a paste into broadcasting Panes asks; null when it needs no question. */
export function pasteQuestion(lines: number, panes: number): string | null {
  if (lines <= 1 && panes <= 1) return null;
  if (panes <= 1) return `Paste ${lines} lines into this shell?`;
  return lines > 1 ? `Paste ${lines} lines into ${panes} Panes?` : null;
}

/** An SGR (1006) or urxvt (1015) mouse report: never broadcast, whatever xterm says made it. */
export function isMouseReport(bytes: Uint8Array): boolean {
  return /^\x1b\[<?\d+;\d+;\d+[Mm]$/.test(new TextDecoder().decode(bytes));
}
