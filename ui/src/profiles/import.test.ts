import { describe, expect, it } from "vitest";
import { byFolder, initialSelection, keysInUse, withJumps, withoutJumps, type Plan, type Planned } from "./import";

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

describe("Jump Hosts in a selection", () => {
  // e goes through f, which goes through g; h goes through the saved b.
  const chain: Plan = { ...plan, profiles: [...plan.profiles, p("e", "", { jump: 5 }), p("f", "", { jump: 6 }), p("g", ""), p("h", "", { jump: 1 })] };

  it("come along with the entries that need them, unless already saved", () => {
    expect([...withJumps(chain, new Set([4]))].sort()).toEqual([4, 5, 6]);
    expect([...withJumps(chain, new Set([7]))]).toEqual([7]);
  });

  it("take their dependents with them when left out", () => {
    expect([...withoutJumps(chain, new Set([0, 4, 5, 6]), [6])]).toEqual([0]);
    expect([...withoutJumps(chain, new Set([4, 5, 6]), [4])].sort()).toEqual([5, 6]);
  });
});
