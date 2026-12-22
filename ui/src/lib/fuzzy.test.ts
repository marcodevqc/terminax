import { describe, expect, it } from "vitest";
import { fuzzy } from "./fuzzy";

describe("fuzzy", () => {
  it("matches characters in order, case-insensitively", () => {
    expect(fuzzy("PWEB", "prod-web-1")).not.toBeNull();
    expect(fuzzy("bew", "prod-web-1")).toBeNull();
    expect(fuzzy("", "anything")).toEqual({ score: 0, hits: [] });
    expect(fuzzy("toolong", "short")).toBeNull();
  });

  it("highlights word starts over earlier letters", () => {
    expect(fuzzy("pw1", "prod-web-1")!.hits).toEqual([0, 5, 9]);
    expect(fuzzy("sp", "Split right")!.hits).toEqual([0, 1]);
    expect(fuzzy("nt", "New tab")!.hits).toEqual([0, 4]);
    expect(fuzzy("ls", "lockScreen")!.hits).toEqual([0, 4]);
  });

  it("ranks a run of letters and a word start above scattered ones", () => {
    const score = (q: string, t: string) => fuzzy(q, t)!.score;
    expect(score("web", "prod-web-1")).toBeGreaterThan(score("web", "w-e-b"));
    expect(score("db", "prod-db")).toBeGreaterThan(score("db", "dashboard"));
    expect(score("split", "Split right")).toBeGreaterThan(score("split", "s p l i t"));
  });

  it("ignores spaces in the query", () => {
    expect(fuzzy("new tab", "New tab")!.hits).toEqual([0, 1, 2, 4, 5, 6]);
  });
});
