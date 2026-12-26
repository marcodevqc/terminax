import { describe, expect, it } from "vitest";
import { HISTORY, remember, step, target } from "./compose";

describe("compose history", () => {
  it("keeps what was sent, newest first, without repeats, up to HISTORY", () => {
    let h: string[] = [];
    h = remember(h, "ls", false);
    h = remember(h, "uptime", false);
    h = remember(h, "ls", false);
    expect(h).toEqual(["ls", "uptime"]);
    for (let i = 0; i < HISTORY + 5; i++) h = remember(h, `c${i}`, false);
    expect(h.length).toBe(HISTORY);
  });
  it("never keeps what went to a Burner Pane, nor blank text", () => {
    expect(remember(["a"], "secret", true)).toEqual(["a"]);
    expect(remember(["a"], "  \n", false)).toEqual(["a"]);
  });
  it("steps back and forth through it, -1 being the draft", () => {
    expect(step(-1, 1, 3)).toBe(0);
    expect(step(2, 1, 3)).toBe(2);
    expect(step(0, -1, 3)).toBe(-1);
    expect(step(-1, -1, 3)).toBe(-1);
    expect(step(-1, 1, 0)).toBe(-1);
  });
});

describe("compose target", () => {
  it("sends to every Broadcast Pane only when asked and when the active Pane is one of several", () => {
    expect(target(true, "a", ["a", "b"])).toEqual({ solo: false, panes: 2 });
    expect(target(false, "a", ["a", "b"])).toEqual({ solo: true, panes: 1 });
    expect(target(true, "c", ["a", "b"])).toEqual({ solo: true, panes: 1 });
    expect(target(true, "a", ["a"])).toEqual({ solo: true, panes: 1 });
  });
});
