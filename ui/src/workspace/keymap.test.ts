import { describe, expect, it } from "vitest";
import { chordOf, conflicts, display, normal, shellRisk } from "./keymap";

const ev = (key: string, mods: Partial<Record<"ctrlKey" | "altKey" | "shiftKey" | "metaKey", boolean>> = {}) => ({ key, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...mods });

describe("key bindings", () => {
  it("reads chords from key presses in one normal form", () => {
    expect(chordOf(ev("p", { ctrlKey: true, shiftKey: true }))).toBe("Ctrl+Shift+P");
    expect(chordOf(ev("ArrowLeft", { altKey: true }))).toBe("Alt+ArrowLeft");
    expect(chordOf(ev("Shift", { shiftKey: true }))).toBeNull();
    expect(normal("shift+ctrl+p")).toBe("Ctrl+Shift+P");
    expect(normal("Ctrl++")).toBe("Ctrl++");
    expect(display("Alt+ArrowUp")).toBe("Alt+↑");
  });

  it("finds conflicts, ignoring cleared bindings", () => {
    const c = conflicts([
      { name: "New tab", keys: "Ctrl+Shift+T" },
      { name: "Deploy", keys: "shift+ctrl+t" },
      { name: "Find", keys: "" },
      { name: "Split", keys: "" },
      { name: "Lock", keys: "Ctrl+Shift+L" },
    ]);
    expect([...c]).toEqual([["Ctrl+Shift+T", ["New tab", "Deploy"]]]);
  });

  it("warns before taking a key the shell needs", () => {
    expect(shellRisk("Ctrl+C")).toMatch(/interrupts/);
    expect(shellRisk("Ctrl+D")).toMatch(/logs out/);
    expect(shellRisk("Ctrl+Z")).toMatch(/suspends/);
    expect(shellRisk("Ctrl+R")).toMatch(/control key/);
    expect(shellRisk("A")).toMatch(/typed/);
    expect(shellRisk("Shift+A")).toMatch(/types/);
    expect(shellRisk("Alt+B")).toMatch(/editing/);
    expect(shellRisk("Ctrl+Shift+C")).toBeNull();
    expect(shellRisk("Alt+ArrowLeft")).toBeNull();
    expect(shellRisk("F5")).toMatch(/typed/);
  });
});
