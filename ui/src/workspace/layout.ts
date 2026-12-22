// A Tab's Panes as an immutable tree of splits. Pure functions only, so it is easy to test.

export type Dir = "row" | "column"; // row: side by side; column: stacked
export type PaneNode = { type: "pane"; id: string };
export type SplitNode = { type: "split"; id: string; dir: Dir; children: LayoutNode[]; sizes: number[] };
export type LayoutNode = PaneNode | SplitNode;

export const MIN_SIZE = 0.08;

export const pane = (id: string): PaneNode => ({ type: "pane", id });

export function paneIds(n: LayoutNode): string[] {
  return n.type === "pane" ? [n.id] : n.children.flatMap(paneIds);
}

/** Split `target` in `dir`, putting `newId` after it. Same-direction splits stay flat. */
export function split(root: LayoutNode, target: string, dir: Dir, newId: string, splitId: string): LayoutNode {
  const go = (n: LayoutNode): LayoutNode => {
    if (n.type === "pane") {
      return n.id === target ? { type: "split", id: splitId, dir, children: [n, pane(newId)], sizes: [0.5, 0.5] } : n;
    }
    const i = n.children.findIndex((c) => c.type === "pane" && c.id === target);
    if (i >= 0 && n.dir === dir) {
      const half = n.sizes[i]! / 2;
      const children = [...n.children.slice(0, i + 1), pane(newId), ...n.children.slice(i + 1)];
      const sizes = [...n.sizes.slice(0, i), half, half, ...n.sizes.slice(i + 1)];
      return { ...n, children, sizes };
    }
    return { ...n, children: n.children.map(go) };
  };
  return go(root);
}

/** Remove a Pane. Returns null when it was the last one. Single-child splits collapse. */
export function close(root: LayoutNode, target: string): LayoutNode | null {
  const go = (n: LayoutNode): LayoutNode | null => {
    if (n.type === "pane") return n.id === target ? null : n;
    const kept: LayoutNode[] = [];
    const sizes: number[] = [];
    n.children.forEach((c, i) => {
      const r = go(c);
      if (r) {
        kept.push(r);
        sizes.push(n.sizes[i]!);
      }
    });
    if (kept.length === 0) return null;
    if (kept.length === 1) return kept[0]!;
    const total = sizes.reduce((a, b) => a + b, 0);
    return { ...n, children: kept, sizes: sizes.map((s) => s / total) };
  };
  return go(root);
}

/** Move the divider after child `index` of split `splitId` by `delta` (a fraction of the split). */
export function resize(root: LayoutNode, splitId: string, index: number, delta: number): LayoutNode {
  const go = (n: LayoutNode): LayoutNode => {
    if (n.type === "pane") return n;
    if (n.id !== splitId) return { ...n, children: n.children.map(go) };
    const a = n.sizes[index];
    const b = n.sizes[index + 1];
    if (a === undefined || b === undefined) return n;
    const d = Math.max(MIN_SIZE - a, Math.min(b - MIN_SIZE, delta));
    const sizes = [...n.sizes];
    sizes[index] = a + d;
    sizes[index + 1] = b - d;
    return { ...n, sizes };
  };
  return go(root);
}

export type Rect = { x: number; y: number; w: number; h: number };

/** Each Pane's rectangle in a unit square. */
export function rects(root: LayoutNode, r: Rect = { x: 0, y: 0, w: 1, h: 1 }): Map<string, Rect> {
  const out = new Map<string, Rect>();
  const go = (n: LayoutNode, r: Rect) => {
    if (n.type === "pane") return void out.set(n.id, r);
    let off = 0;
    n.children.forEach((c, i) => {
      const s = n.sizes[i]!;
      go(c, n.dir === "row" ? { x: r.x + off * r.w, y: r.y, w: s * r.w, h: r.h } : { x: r.x, y: r.y + off * r.h, w: r.w, h: s * r.h });
      off += s;
    });
  };
  go(root, r);
  return out;
}

export type Direction = "left" | "right" | "up" | "down";

/** The Pane next to `from` in `direction`, preferring the one that overlaps it most. */
export function neighbor(root: LayoutNode, from: string, direction: Direction): string | null {
  const all = rects(root);
  const a = all.get(from);
  if (!a) return null;
  const eps = 1e-6;
  let best: { id: string; score: number } | null = null;
  for (const [id, b] of all) {
    if (id === from) continue;
    const horizontal = direction === "left" || direction === "right";
    const touches =
      direction === "left" ? Math.abs(b.x + b.w - a.x) < eps
      : direction === "right" ? Math.abs(a.x + a.w - b.x) < eps
      : direction === "up" ? Math.abs(b.y + b.h - a.y) < eps
      : Math.abs(a.y + a.h - b.y) < eps;
    if (!touches) continue;
    const overlap = horizontal
      ? Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y)
      : Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x);
    if (overlap > eps && (!best || overlap > best.score)) best = { id, score: overlap };
  }
  return best?.id ?? null;
}
