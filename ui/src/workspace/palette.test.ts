import { describe, expect, it } from "vitest";
import { LIMIT, rank, type Entry } from "./palette";

const noop = () => {};
const profile = (id: string, label: string, host = `${label}.example.net`): Entry => ({ id: `profile:${id}`, kind: "profile", label, detail: `deploy@${host}:22`, run: noop });
const action = (label: string, keys?: string): Entry => ({ id: `action:${label}`, kind: "action", label, keys, run: noop });
const theme = (label: string): Entry => ({ id: `theme:${label}`, kind: "theme", label: `Theme: ${label}`, run: noop });

const entries = [profile("a", "prod-web-1"), profile("b", "prod-db"), profile("c", "nas", "storage.lan"), action("New tab", "Ctrl+Shift+T"), action("Split right", "Ctrl+Shift+D"), theme("Graphite")];
const labels = (r: ReturnType<typeof rank>) => r.groups.map((g) => `${g.heading}: ${g.items.map((i) => i.entry.label).join(", ")}`);

describe("command palette ranking", () => {
  it("with no query: recent Profiles first, then actions, the other Profiles, themes", () => {
    expect(labels(rank(entries, "", ["profile:b", "profile:gone"]))).toEqual([
      "Recent: prod-db",
      "Actions: New tab, Split right",
      "Profiles: nas, prod-web-1",
      "Themes: Theme: Graphite",
    ]);
  });

  it("lists a Profile's variants only once typed for, under the Profile", () => {
    const tor: Entry = { id: "variant:tor:b", kind: "variant", label: "prod-db through Tor", detail: "deploy@prod-db.example.net:22", run: noop };
    expect(labels(rank([...entries, tor], "", []))).not.toContainEqual(expect.stringContaining("through Tor"));
    expect(rank([...entries, tor], "prod-db", []).groups[0]!.items.map((i) => i.entry.label)).toEqual(["prod-db", "prod-db through Tor"]);
  });

  it("ranks matches, lifts recent Profiles, and highlights the matched characters", () => {
    const r = rank(entries, "prod", []);
    expect(r.groups[0]!.items.map((i) => i.entry.label)).toEqual(["prod-db", "prod-web-1"]);
    expect(rank(entries, "prod", ["profile:a"]).groups[0]!.items[0]!.entry.label).toBe("prod-web-1");
    expect(rank(entries, "pw1", []).groups[0]!.items[0]!.hits).toEqual([0, 5, 9]);
  });

  it("finds a Profile by its host and highlights it there", () => {
    const hit = rank(entries, "storage", []).groups[0]!.items[0]!;
    expect(hit.entry.label).toBe("nas");
    expect(hit.hits).toEqual([]);
    expect(hit.detailHits).toEqual([7, 8, 9, 10, 11, 12, 13]);
  });

  it("finds actions and themes, and nothing for a miss", () => {
    expect(rank(entries, "split", []).groups[0]!.items[0]!.entry.label).toBe("Split right");
    expect(rank(entries, "graph", []).groups[0]!.items[0]!.entry.kind).toBe("theme");
    expect(rank(entries, "zzzz", []).groups).toEqual([]);
  });

  it("shows at most LIMIT rows and counts the Profiles left out", () => {
    const many = Array.from({ length: 500 }, (_, i) => profile(String(i), `host-${i}`));
    const empty = rank(many, "", []);
    expect(empty.groups.find((g) => g.heading === "Profiles")!.items).toHaveLength(LIMIT);
    expect(empty.more).toBe(500 - LIMIT);
    const typed = rank(many, "host", []);
    expect(typed.groups[0]!.items).toHaveLength(LIMIT);
    expect(typed.more).toBe(500 - LIMIT);
    expect(rank(many, "host-499", []).more).toBe(0);
  });
  it("lists the Pane's Snippets after Recent, and finds one by its text", () => {
    const snip: Entry = { id: "snippet:disk", kind: "snippet", label: "Disk use", detail: "df -h {{path:/}}", run: noop };
    expect(labels(rank([...entries, snip], "", []))[0]).toBe("Snippets: Disk use");
    expect(rank([...entries, snip], "df -h", []).groups[0]!.items[0]!.entry.id).toBe("snippet:disk");
  });
});
