import { describe, expect, it } from "vitest";
import { close, neighbor, pane, paneIds, rects, resize, split, type LayoutNode } from "./layout";

const sum = (xs: number[]) => xs.reduce((a, b) => a + b, 0);

describe("layout tree", () => {
  it("splits a lone pane into two halves", () => {
    const t = split(pane("a"), "a", "row", "b", "s1");
    expect(t).toEqual({ type: "split", id: "s1", dir: "row", children: [pane("a"), pane("b")], sizes: [0.5, 0.5] });
  });

  it("keeps same-direction splits flat and halves only the target", () => {
    let t: LayoutNode = split(pane("a"), "a", "row", "b", "s1");
    t = split(t, "a", "row", "c", "s2");
    expect(paneIds(t)).toEqual(["a", "c", "b"]);
    expect(t.type === "split" && t.sizes).toEqual([0.25, 0.25, 0.5]);
  });

  it("nests a cross-direction split", () => {
    let t: LayoutNode = split(pane("a"), "a", "row", "b", "s1");
    t = split(t, "b", "column", "c", "s2");
    expect(t.type === "split" && t.children[1]).toMatchObject({ type: "split", dir: "column" });
  });

  it("closing collapses single-child splits and renormalises", () => {
    let t: LayoutNode = split(pane("a"), "a", "row", "b", "s1");
    t = split(t, "b", "column", "c", "s2");
    const t2 = close(t, "c")!;
    expect(t2).toEqual({ type: "split", id: "s1", dir: "row", children: [pane("a"), pane("b")], sizes: [0.5, 0.5] });
    expect(close(close(t2, "a")!, "b")).toBeNull();
    const t3 = close(split(split(pane("a"), "a", "row", "b", "s"), "b", "row", "c", "s"), "a")!;
    expect(t3.type === "split" && sum(t3.sizes)).toBeCloseTo(1);
  });

  it("resize clamps at the minimum size and preserves the total", () => {
    const t = split(pane("a"), "a", "row", "b", "s1");
    const r = resize(t, "s1", 0, 0.9);
    expect(r.type === "split" && r.sizes[1]).toBeCloseTo(0.08);
    expect(r.type === "split" && sum(r.sizes)).toBeCloseTo(1);
    expect(resize(t, "s1", 5, 0.1)).toEqual(t);
  });

  it("computes rects and neighbours", () => {
    // a | (b over c)
    let t: LayoutNode = split(pane("a"), "a", "row", "b", "s1");
    t = split(t, "b", "column", "c", "s2");
    expect(rects(t).get("c")).toEqual({ x: 0.5, y: 0.5, w: 0.5, h: 0.5 });
    expect(neighbor(t, "a", "right")).toBe("b");
    expect(neighbor(t, "c", "left")).toBe("a");
    expect(neighbor(t, "b", "down")).toBe("c");
    expect(neighbor(t, "c", "up")).toBe("b");
    expect(neighbor(t, "a", "left")).toBeNull();
  });
});
