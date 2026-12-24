import { describe, expect, it } from "vitest";
import { byFolder, initialSelection, keysInUse, type Plan, type Planned } from "./import";

const p = (name: string, folder: string, extra: Partial<Planned> = {}): Planned => ({
  name, folder, protocol: "ssh", host: `${name}.example.net`, port: 22, user: "ops", logins: ["password"], keyPath: null, jump: null, duplicate: null, notes: [], ...extra,
});
const plan: Plan = {
  profiles: [p("a", "Prod", { keyPath: "/k1" }), p("b", "", { duplicate: "x" }), p("c", "Dev"), p("d", "Prod", { keyPath: "/k2" })],
  keys: ["/k1", "/k2"],
  skipped: [],
  ignored: 0,
  notes: [],
};

describe("import plan", () => {
  it("starts with everything not already saved", () => {
    expect([...initialSelection(plan)]).toEqual([0, 2, 3]);
  });

  it("groups by folder, the top level last", () => {
    expect(byFolder(plan)).toEqual([
      { folder: "Dev", items: [2] },
      { folder: "Prod", items: [0, 3] },
      { folder: "", items: [1] },
    ]);
  });

  it("offers only the readable keys selected entries use", () => {
    const keys = [
      { path: "/k1", found: true, putty: false, encrypted: false, problem: null },
      { path: "/k2", found: false, putty: false, encrypted: false, problem: "missing" },
    ];
    expect(keysInUse(plan, keys, new Set([0, 3])).map((k) => k.path)).toEqual(["/k1"]);
    expect(keysInUse(plan, keys, new Set([2]))).toEqual([]);
  });
});
