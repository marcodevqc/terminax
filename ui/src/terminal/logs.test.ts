import { describe, expect, it, vi } from "vitest";

vi.mock("@/lib/ipc", () => ({ inTauri: false }));

describe("session logs", () => {
  it("a Burner Session from a logging Profile starts no log", async () => {
    const { autoLog } = await import("./logs");
    const spec = { folder: "/home/me/logs", raw: false, stamps: true };
    expect(autoLog(spec, false)).toBe(spec);
    expect(autoLog(spec, true)).toBeNull();
    expect(autoLog(null, false)).toBeNull();
    expect(autoLog({ ...spec, folder: "" }, false)).toBeNull();
  });

  it("starts, shows its file, and is forgotten when the Session changes", async () => {
    const { fileName, forget, startLog, useLogs } = await import("./logs");
    await startLog("p1", 7, "prod", { folder: "/logs", raw: true, stamps: false });
    const on = useLogs.getState().on.p1!;
    expect(on.session).toBe(7);
    expect(fileName(on.path)).toBe("prod-demo.raw");
    expect(fileName("C:\\logs\\a.log")).toBe("a.log");
    forget("p1");
    expect(useLogs.getState().on.p1).toBeUndefined();
  });
});
