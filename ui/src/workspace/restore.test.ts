import { describe, expect, it } from "vitest";
import type { Profile } from "@/profiles/model";
import type { TerminalTab } from "@/store";
import { restore, serialize, type PaneFacts } from "./restore";

const web: Profile = { id: "web", name: "web", protocol: "ssh", host: "web.lan", port: 22, user: "me", logins: ["password"], key: null, jump: null, folder: "", tags: [], color: null };

const tab = (id: string, layout: TerminalTab["layout"], activePane: string, zoomed = false): TerminalTab => ({ kind: "terminal", id, title: null, layout, activePane, activity: false, zoomed });
const nested: TerminalTab["layout"] = {
  type: "split", id: "s1", dir: "row", sizes: [0.3, 0.7],
  children: [{ type: "pane", id: "a" }, { type: "split", id: "s2", dir: "column", sizes: [0.5, 0.5], children: [{ type: "pane", id: "b" }, { type: "pane", id: "c" }] }],
};
const facts: Record<string, PaneFacts> = {
  a: { profile: null, burner: false, cwd: "/home/me/src", files: null },
  b: { profile: "web", burner: false, cwd: "/ignored", files: "/var/www" },
  c: { profile: "gone", burner: false, cwd: null, files: null },
  x: { profile: "web", burner: true, cwd: null, files: null },
};
let n = 0;
const uid = () => `n${++n}`;

describe("workspace restore", () => {
  it("keeps nested splits, sizes, the zoomed Pane and the File Panel", () => {
    const saved = serialize([tab("t1", nested, "c", true)], "t1", (id) => facts[id]!)!;
    expect(saved.tabs[0]).toMatchObject({ activePane: "c", zoomed: true });
    const back = restore(saved, [web], uid);
    const t = back.tabs[0]!;
    expect(t.zoomed).toBe(true);
    expect(t.layout).toMatchObject({ type: "split", dir: "row", sizes: [0.3, 0.7], children: [{ type: "pane" }, { type: "split", dir: "column" }] });
    const [a, b, c] = Object.keys(back.panes);
    expect(t.activePane).toBe(c);
    expect(back.panes[a!]).toEqual({ profile: null, missing: null, cwd: "/home/me/src", files: null });
    expect(back.panes[b!]).toMatchObject({ profile: web, cwd: null, files: "/var/www" });
    expect(back.panes[c!]).toMatchObject({ profile: null, missing: "gone" });
  });

  it("leaves Burner Panes and their Tabs out", () => {
    const withBurner = tab("t1", { type: "split", id: "s", dir: "row", sizes: [0.5, 0.5], children: [{ type: "pane", id: "a" }, { type: "pane", id: "x" }] }, "x", true);
    const saved = serialize([withBurner, tab("t2", { type: "pane", id: "x" }, "x")], "t2", (id) => facts[id]!)!;
    expect(saved.tabs).toHaveLength(1);
    expect(saved.tabs[0]).toMatchObject({ layout: { type: "pane", id: "a" }, activePane: "a", zoomed: false });
    expect(JSON.stringify(saved)).not.toContain('"x"');
    expect(serialize([tab("t2", { type: "pane", id: "x" }, "x")], "t2", (id) => facts[id]!)).toBeNull();
  });

  it("restores into fresh ids", () => {
    const saved = serialize([tab("t1", { type: "pane", id: "a" }, "a")], "t1", (id) => facts[id]!)!;
    const back = restore(saved, [], uid);
    expect(back.tabs[0]!.id).not.toBe("t1");
    expect(Object.keys(back.panes)).not.toContain("a");
  });
});
