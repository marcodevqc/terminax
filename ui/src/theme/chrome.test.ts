import { describe, expect, it } from "vitest";
import themes from "../../../crates/terminax-core/src/themes.json";
import { contrast, hexToOklch, mix, oklchToHex } from "./color";
import { deriveChrome } from "./chrome";
import type { Theme } from "./types";

describe("color", () => {
  it("round-trips hex through OKLCH", () => {
    for (const hex of ["#0e0f11", "#ffb547", "#fdf6e3", "#2b303b", "#ff5555"]) {
      expect(oklchToHex(hexToOklch(hex))).toBe(hex);
    }
  });

  it("matches WCAG contrast", () => {
    expect(contrast("#000000", "#ffffff")).toBeCloseTo(21, 5);
    expect(contrast("#777777", "#ffffff")).toBeCloseTo(4.48, 2);
  });

  it("mixes endpoints exactly", () => {
    expect(mix("#102030", "#f0e0d0", 0)).toBe("#102030");
    expect(mix("#102030", "#f0e0d0", 1)).toBe("#f0e0d0");
  });
});

describe("deriveChrome", () => {
  it.each(themes as Theme[])("$name chrome text meets AA on every surface", (t) => {
    const c = deriveChrome(t);
    for (const surface of [c.paper, c.paper2, c.paper3]) {
      expect(contrast(c.ink, surface)).toBeGreaterThanOrEqual(7);
      expect(contrast(c.ink2, surface)).toBeGreaterThanOrEqual(4.5);
      expect(contrast(c.muted, surface)).toBeGreaterThanOrEqual(4.5);
    }
    expect(contrast(c.accent, c.paper)).toBeGreaterThanOrEqual(3);
    expect(contrast(c.accentInk, c.accent)).toBeGreaterThanOrEqual(4.5);
  });

  it("uses the config accent over the theme's", () => {
    const t = (themes as Theme[])[0]!;
    expect(deriveChrome(t, "#c8ff4d").accent).toBe("#c8ff4d");
  });

  it("never fails on a low-contrast imported theme", () => {
    const t = { ...(themes as Theme[])[0]!, foreground: "#202224", background: "#1a1c1e", accent: "#202020" };
    const c = deriveChrome(t);
    expect(contrast(c.ink, c.paper3)).toBeGreaterThanOrEqual(7);
    expect(contrast(c.accent, c.paper)).toBeGreaterThanOrEqual(3);
  });
});
