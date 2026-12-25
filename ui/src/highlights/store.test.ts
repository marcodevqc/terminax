import { describe, expect, it, vi } from "vitest";

vi.mock("@/terminal/host", () => ({ getHost: () => undefined }));
vi.mock("@/store", () => ({ useStore: { getState: () => ({}), subscribe: () => {} } }));
vi.mock("@/lib/ipc", () => ({ inTauri: false, rulesList: vi.fn(), rulesSave: vi.fn() }));

describe("notification text", () => {
  it("shows server output as text: no markup, controls or bidi overrides", async () => {
    const { plain } = await import("./store");
    expect(plain('<a href="x">pwn</a> & \u202egnp.exe\x1b[31m')).toBe('&lt;a href="x"&gt;pwn&lt;/a&gt; &amp; gnp.exe[31m');
  });
});

describe("triggers", () => {
  it("fire once for a match, even when output repeats it straight away; another trigger still fires", async () => {
    const { fireTrigger } = await import("./store");
    const bell = vi.fn();
    const t = { id: "t1", name: "x", pattern: "done", regex: false, ignoreCase: false, action: { kind: "bell" as const }, profiles: [], allowed: [], enabled: true };
    fireTrigger("p1", t, "build done", bell);
    fireTrigger("p1", t, "build done", bell);
    expect(bell).toHaveBeenCalledTimes(1);
    fireTrigger("p1", { ...t, id: "t2" }, "build done", bell);
    fireTrigger("p2", t, "build done", bell);
    expect(bell).toHaveBeenCalledTimes(3);
  });
});
