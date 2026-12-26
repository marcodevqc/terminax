// Key bindings (M6-09): chords as text ("Ctrl+Shift+P", "Alt+ArrowLeft"), what they show as,
// which ones collide, and which ones would take a key the shell needs.

const MODS = ["Ctrl", "Alt", "Shift", "Meta"] as const;

/** The chord a key press makes; null for a modifier on its own. */
export function chordOf(e: Pick<KeyboardEvent, "key" | "ctrlKey" | "altKey" | "shiftKey" | "metaKey">): string | null {
  if (["Control", "Alt", "Shift", "Meta", "AltGraph", "Dead", "Unidentified"].includes(e.key)) return null;
  const key = e.key === " " ? "Space" : e.key.length === 1 ? e.key.toUpperCase() : e.key;
  const mods = [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Meta"].filter(Boolean);
  return [...mods, key].join("+");
}

/** Normal form: modifiers in a fixed order, so "Shift+Ctrl+p" and "Ctrl+Shift+P" are one chord. */
export function normal(chord: string): string {
  const parts = chord.split("+");
  // "Ctrl++" is Ctrl with the plus key.
  const key = chord.endsWith("++") ? "+" : parts.pop()!;
  const mods = MODS.filter((m) => parts.some((p) => p.toLowerCase() === m.toLowerCase()));
  return [...mods, key.length === 1 ? key.toUpperCase() : key].join("+");
}

const ARROWS: Record<string, string> = { ArrowLeft: "←", ArrowRight: "→", ArrowUp: "↑", ArrowDown: "↓" };
/** As shown in menus and the palette. */
export const display = (chord: string) => (chord ? chord.replace(/Arrow(Left|Right|Up|Down)$/, (a) => ARROWS[a]!) : "");

/** Why a chord would take a key a shell or a program in it needs, or null. Plain keys type;
 * Ctrl+letter is Ctrl+C, Ctrl+D, Ctrl+Z and readline's editing; Alt+letter is readline's meta. */
export function shellRisk(chord: string): string | null {
  const parts = normal(chord).split("+");
  const key = parts.pop()!;
  const mods = new Set(parts);
  if (!mods.size) return `${key} on its own is typed into the terminal.`;
  if (mods.size === 1 && mods.has("Shift") && key.length === 1) return `Shift+${key} types a character.`;
  const letter = /^[A-Z@[\\\]^_]$/.test(key);
  if (mods.size === 1 && mods.has("Ctrl") && letter) {
    const named: Record<string, string> = { C: "interrupts the running program", D: "ends input or logs out", Z: "suspends the running program" };
    return `Ctrl+${key} ${named[key] ?? "is a control key shells and editors use"}.`;
  }
  if (mods.size === 1 && mods.has("Alt") && /^[A-Z0-9.]$/.test(key)) return `Alt+${key} is a shell editing key.`;
  return null;
}

/** Chords bound more than once, each with the names of what uses it. Empty chords are unbound. */
export function conflicts(bound: { name: string; keys: string }[]): Map<string, string[]> {
  const by = new Map<string, string[]>();
  for (const b of bound) {
    if (!b.keys) continue;
    const k = normal(b.keys);
    by.set(k, [...(by.get(k) ?? []), b.name]);
  }
  return new Map([...by].filter(([, names]) => names.length > 1));
}
