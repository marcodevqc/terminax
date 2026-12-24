import { describe, expect, it } from "vitest";
import { isMouseReport, others, pasteQuestion, shown, toggle, toggleAll } from "./broadcast";

describe("Broadcast Input", () => {
  const ids = ["a", "b", "c"];

  it("chooses Panes one by one, or all of a Tab at once", () => {
    expect(toggle(["a"], "b")).toEqual(["a", "b"]);
    expect(toggle(["a", "b"], "a")).toEqual(["b"]);
    expect(toggleAll(["a"], ids)).toEqual(ids);
    expect(toggleAll(ids, ids)).toEqual([]);
  });

  it("sends typing in a chosen Pane to the other live chosen Panes", () => {
    const live = (id: string) => id !== "c";
    expect(others(["a", "b", "c"], ids, "a", live)).toEqual(["b"]);
    expect(others(["a", "b"], ids, "c", () => true), "a Pane not chosen types only to itself").toEqual([]);
  });

  it("forgets closed Panes", () => {
    expect(shown(["a", "gone"], ids)).toEqual(["a"]);
    expect(others(["a", "gone"], ids, "a", () => true)).toEqual([]);
  });

  it("asks before a multi-line paste, naming how many Panes get it", () => {
    expect(pasteQuestion(1, 1)).toBeNull();
    expect(pasteQuestion(1, 3)).toBeNull();
    expect(pasteQuestion(4, 1)).toBe("Paste 4 lines into this shell?");
    expect(pasteQuestion(4, 3)).toBe("Paste 4 lines into 3 Panes?");
  });
});

describe("isMouseReport", () => {
  const b = (s: string) => new TextEncoder().encode(s);
  it("spots SGR and urxvt mouse reports, not keys", () => {
    expect(isMouseReport(b("\x1b[<0;12;5M"))).toBe(true);
    expect(isMouseReport(b("\x1b[<35;80;24m"))).toBe(true);
    expect(isMouseReport(b("\x1b[32;12;5M"))).toBe(true);
    for (const key of ["ls\r", "\x1b[A", "\x1b[1;5C", "\x1b[200~", "M"]) expect(isMouseReport(b(key)), key).toBe(false);
  });
});
