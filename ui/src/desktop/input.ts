// Pointer and wheel arithmetic for the desktop Pane, kept free of the DOM so it can be tested.

/** One wheel notch, in the units desktop.rs takes. */
export const NOTCH = 120;

/** The desktop pixel under a point, whatever size the canvas is drawn at; clamped to the desktop. */
export function toDesktop(clientX: number, clientY: number, rect: { left: number; top: number; width: number; height: number }, w: number, h: number) {
  const clamp = (v: number, max: number) => Math.min(Math.max(0, Math.floor(v)), Math.max(0, max - 1));
  return { x: clamp(((clientX - rect.left) * w) / (rect.width || 1), w), y: clamp(((clientY - rect.top) * h) / (rect.height || 1), h) };
}

/**
 * Adds a wheel event to `carry` (what is left of a notch) and returns whole notches to send, at
 * most 10 either way. Lines and pages count as notches; pixels as 100 per notch, as browsers
 * scroll. Positive is up or right.
 */
export function wheelStep(carry: number, e: { deltaX: number; deltaY: number; deltaMode: number }) {
  const vertical = Math.abs(e.deltaY) >= Math.abs(e.deltaX);
  const delta = vertical ? -e.deltaY : e.deltaX;
  const total = carry + (e.deltaMode === 0 ? delta / 100 : e.deltaMode === 1 ? delta / 3 : delta) * NOTCH;
  const notches = Math.trunc(total / NOTCH);
  return { vertical, units: Math.max(-10, Math.min(10, notches)) * NOTCH, carry: total - notches * NOTCH };
}
