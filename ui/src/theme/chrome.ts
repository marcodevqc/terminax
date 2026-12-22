// The window takes its colors from the active terminal theme, so chrome and terminal read as one
// surface. Every text color is pushed until it meets WCAG AA against the surface it sits on.

import { contrast, ensureContrast, luminance, mix, shiftL } from "./color";
import type { Theme } from "./types";

export type Chrome = {
  paper: string; // the terminal background itself
  paper2: string; // title bar, status bar, settings panels
  paper3: string; // hover and pressed wells
  ink: string;
  ink2: string;
  muted: string;
  rule: string;
  accent: string;
  accentInk: string; // text on an accent fill
  focus: string;
};

export function deriveChrome(t: Theme, accentOverride?: string | null): Chrome {
  const dark = luminance(t.background) < 0.18;
  const dir = dark ? 1 : -1;
  const paper = t.background;
  const paper2 = shiftL(paper, 0.035 * dir);
  const paper3 = shiftL(paper, 0.075 * dir);
  // Text is checked against the lighter-contrast surface it can sit on (paper3).
  const ink = ensureContrast(t.foreground, paper3, 7);
  const ink2 = ensureContrast(mix(t.foreground, paper, 0.22), paper3, 4.5);
  const muted = ensureContrast(mix(t.foreground, paper, 0.42), paper3, 4.5);
  const rule = mix(paper, t.foreground, dark ? 0.14 : 0.16);
  const accentBase = accentOverride ?? t.accent ?? t.ansi[3] ?? t.cursor;
  const accent = ensureContrast(accentBase, paper, 3);
  const accentInk = contrast("#000000", accent) >= contrast("#ffffff", accent) ? mix("#000000", paper, 0.15) : "#ffffff";
  return { paper, paper2, paper3, ink, ink2, muted, rule, accent, accentInk, focus: accent };
}

const VARS: Record<keyof Chrome, string> = {
  paper: "--color-paper",
  paper2: "--color-paper-2",
  paper3: "--color-paper-3",
  ink: "--color-ink",
  ink2: "--color-ink-2",
  muted: "--color-muted",
  rule: "--color-rule",
  accent: "--color-accent",
  accentInk: "--color-accent-ink",
  focus: "--color-focus",
};

export function applyChrome(c: Chrome, el: HTMLElement = document.documentElement) {
  for (const [k, v] of Object.entries(VARS)) el.style.setProperty(v, c[k as keyof Chrome]);
  el.style.colorScheme = luminance(c.paper) < 0.18 ? "dark" : "light";
}
