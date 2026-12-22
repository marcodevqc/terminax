// Pasted text is untrusted: it may come from a web page with hidden control characters.

/**
 * Normalise line endings to \n and drop control characters other than tab and newline.
 * Dropping ESC is what stops a paste from closing bracketed paste (\x1b[201~) and typing
 * its own commands; dropping C1 covers the 8-bit CSI (\x9b) form of the same trick.
 */
export function sanitizePaste(text: string): string {
  return text.replace(/\r\n?/g, "\n").replace(/[\x00-\x08\x0b-\x1f\x7f-\x9f]/g, "");
}

/** Lines in sanitized text, ignoring one trailing newline. */
export function pasteLines(clean: string): string[] {
  return clean.replace(/\n$/, "").split("\n");
}

/**
 * What to actually send: a single line loses its trailing newline so it never runs by itself;
 * several lines are sent as they are, after the user has confirmed.
 */
export function pastePayload(clean: string): string {
  return pasteLines(clean).length === 1 ? clean.replace(/\n$/, "") : clean;
}
