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
