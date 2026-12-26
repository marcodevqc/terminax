import { describe as group, expect, it, vi } from "vitest";

vi.mock("@/store", () => ({ useStore: { getState: () => ({ config: { files: { editor: "", editor_args: [] } } }) } }));
vi.mock("./store", () => ({ paneLabel: () => ({ session: "s", profile: null }) }));
vi.mock("@/lib/ipc", () => ({ inTauri: false }));

group("what the Pane says about its edits", () => {
  it("names one file and its last save, or counts several", async () => {
    const { describe } = await import("./edits");
    const at = new Date(2026, 11, 24, 12, 3).getTime();
    const e = (name: string, savedAt: number | null, state = "editing") => ({ id: 1, pane: "p", name, step: { state } as never, savedAt, error: null });
    expect(describe([])).toBeNull();
    expect(describe([e("nginx.conf", null, "opening")])).toBe("Opening nginx.conf…");
    expect(describe([e("nginx.conf", at)])).toMatch(/^Editing nginx\.conf, saved 12:03/);
    expect(describe([e("a", null), e("b", null, "saving")])).toBe("Editing 2 files, saving…");
  });
});
