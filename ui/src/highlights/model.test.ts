import { describe, expect, it, vi } from "vitest";
import { BUILTIN, check, compile, completeLines, MAX_LINE, MAX_WRAP, runBatch, segments, type Row } from "./model";
import { Matcher, type WorkerLike } from "./matcher";

const rows = (list: Row[]) => (i: number) => list[i];

describe("complete lines", () => {
  it("a line cut between two chunks is read once, when it is finished", () => {
    // Chunk 1: "BUILD SUC" on the cursor row (row 1): not finished.
    let buf: Row[] = [{ text: "$ make", wrapped: false }, { text: "BUILD SUC", wrapped: false }];
    let r = completeLines(rows(buf), 0, 1);
    expect(r).toEqual({ lines: ["$ make"], next: 1 });
    // Chunk 2: "CESSFUL\n" finishes it; the cursor moves to row 2.
    buf = [...buf.slice(0, 1), { text: "BUILD SUCCESSFUL", wrapped: false }, { text: "", wrapped: false }];
    r = completeLines(rows(buf), r.next, 2);
    expect(r).toEqual({ lines: ["BUILD SUCCESSFUL"], next: 2 });
    expect(completeLines(rows(buf), r.next, 2).lines).toEqual([]);
  });

  it("a line wrapped over many rows is cut at MAX_LINE characters", () => {
    const buf: Row[] = [{ text: "x".repeat(80), wrapped: false }, ...Array.from({ length: 200 }, () => ({ text: "x".repeat(80), wrapped: true })), { text: "", wrapped: false }];
    expect(completeLines(rows(buf), 0, 201).lines[0]!.length).toBe(MAX_LINE);
  });

  it("a line still being written over more than MAX_WRAP rows is read in pieces, not walked back", () => {
    const get = (i: number): Row => ({ text: "y", wrapped: i > 0 });
    // Without the bound this waited at row 0 for ever while the line grew.
    const r = completeLines(get, 0, 100_000);
    expect(r.next).toBe(100_000);
    expect(r.lines).toEqual(["y".repeat(MAX_LINE)]);
    // A short line being written still waits.
    expect(completeLines(get, 0, MAX_WRAP - 1)).toEqual({ lines: [], next: 0 });
  });

  it("joins wrapped rows, and waits while the cursor is on one of them", () => {
    const buf: Row[] = [
      { text: "aaaa", wrapped: false },
      { text: "bbbb", wrapped: true },
      { text: "cc", wrapped: true },
    ];
    expect(completeLines(rows(buf), 0, 2)).toEqual({ lines: [], next: 0 });
    expect(completeLines(rows([...buf, { text: "", wrapped: false }]), 0, 3)).toEqual({ lines: ["aaaabbbbcc"], next: 3 });
  });
});

describe("matching", () => {
  it("escapes plain text, keeps regexes, reports bad ones", () => {
    expect(compile({ pattern: "a.b(", regex: false, ignoreCase: true })).toEqual({ source: "a\\.b\\(", flags: "gi" });
    expect(check({ pattern: "a(", regex: true, ignoreCase: false })).toMatch(/./);
    expect(check({ pattern: "a+", regex: true, ignoreCase: false })).toBeNull();
  });

  it("finds every match, never loops on an empty one, and skips a rule that does not compile", () => {
    const rules = [
      { id: "x", source: "o", flags: "g" },
      { id: "empty", source: "z*", flags: "g" },
      { id: "bad", source: "(", flags: "g" },
    ];
    const seen: string[] = [];
    const hits = runBatch(rules, ["foo", "bar"], (id) => seen.push(id));
    expect(hits).toEqual([
      { rule: "x", line: 0, start: 1, end: 2 },
      { rule: "x", line: 0, start: 2, end: 3 },
    ]);
    expect(seen).toEqual(["x", "empty", "bad"]);
  });

  it("the built-in set finds errors, warnings, addresses and UUIDs", () => {
    const rules = BUILTIN.map((h) => ({ id: h.id, ...compile(h) }));
    const hits = runBatch(rules, ["ERROR: cannot reach 10.0.0.12 (warning) id 0b7e6c1a-58a4-4f6b-9d8e-2f1c3a4b5c6d"], () => {});
    expect(new Set(hits.map((h) => h.rule))).toEqual(new Set(BUILTIN.map((h) => h.id)));
  });
});

class Stuck implements WorkerLike {
  onmessage: ((e: { data: unknown }) => void) | null = null;
  terminated = false;
  postMessage(m: { rules: { id: string }[] }) {
    // Announces the first rule, then never answers: a pattern that backtracks forever.
    queueMicrotask(() => this.onmessage?.({ data: { started: m.rules[0]!.id } }));
  }
  terminate() {
    this.terminated = true;
  }
}

describe("time limit", () => {
  it("a batch that overruns stops the worker, turns that rule off, and starts a new worker", async () => {
    vi.useFakeTimers();
    const spawned: Stuck[] = [];
    const slow: string[] = [];
    const m = new Matcher(() => (spawned.push(new Stuck()), spawned.at(-1)!), (id) => slow.push(id));
    const p = m.match([{ id: "evil", source: "(a+)+$", flags: "g" }], ["aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab"]);
    await vi.advanceTimersByTimeAsync(5000);
    await expect(p).resolves.toEqual([]);
    expect(slow).toEqual(["evil"]);
    expect(spawned[0]!.terminated).toBe(true);
    expect(m.isSlow("evil")).toBe(true);
    // The next batch leaves the slow rule out, on a new worker.
    const post = vi.spyOn(Stuck.prototype, "postMessage");
    void m.match([{ id: "evil", source: "x", flags: "g" }, { id: "ok", source: "x", flags: "g" }], ["x"]);
    expect(spawned.length).toBe(2);
    expect(post.mock.calls[0]![0].rules.map((r) => r.id)).toEqual(["ok"]);
    vi.useRealTimers();
  });
});

describe("segments", () => {
  it("a match covers two cells per wide character and splits where the line wraps", () => {
    // "a漢b" on a 3-column row: a=0, 漢=1..2, then b wraps to the next row.
    const cells = [
      { x: 0, y: 5, w: 1 },
      { x: 1, y: 5, w: 2 },
      { x: 0, y: 6, w: 1 },
    ];
    expect(segments(cells, 1, 3)).toEqual([
      { x: 1, y: 5, width: 2 },
      { x: 0, y: 6, width: 1 },
    ]);
  });
});
