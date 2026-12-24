import { describe, expect, it } from "vitest";
import { DEFAULT_CONFIG } from "@/theme/types";
import type { Profile } from "@/profiles/model";
import { bytes, fullest, HISTORY, push, rate, statsOn, uptime, usedOf } from "./stats";

describe("Server Stats figures", () => {
  it("scale their units and stay short", () => {
    expect([0, 999, 1536, 10 * 1024 ** 2, 2 * 1024 ** 4].map(bytes)).toEqual(["0 B", "999 B", "1.5 KB", "10 MB", "2.0 TB"]);
    expect(rate(5e9)).toBe("4.7 GB/s"); // 40 Gbit/s
    expect([NaN, -5, Infinity].map(bytes)).toEqual(["0 B", "0 B", "0 B"]);
    expect(usedOf(5.2 * 1024 ** 3, 15.6 * 1024 ** 3)).toBe("5.2 / 16 GB");
    expect(usedOf(1.93 * 1024 ** 4, 2 * 1024 ** 4)).toBe("1.9 / 2.0 TB");
    expect([59, 7200, 9 * 86400 + 3600].map(uptime)).toEqual(["0m", "2h 0m", "9d 1h"]);
  });

  it("keep a minute of history", () => {
    let h: number[] = [];
    for (let i = 0; i < 100; i++) h = push(h, i);
    expect(h).toHaveLength(HISTORY);
    expect(h.at(-1)).toBe(99);
  });

  it("show the fullest disk", () => {
    expect(fullest([])).toBeNull();
    expect(fullest([{ mount: "/", used: 5, size: 10 }, { mount: "/data", used: 9, size: 10 }, { mount: "/zero", used: 0, size: 0 }])?.mount).toBe("/data");
  });

  it("follow the setting unless the Profile overrides it, for SSH only", () => {
    const p = { protocol: "ssh" } as Profile;
    const off = { ...DEFAULT_CONFIG, terminal: { ...DEFAULT_CONFIG.terminal, server_stats: false } };
    expect(statsOn(DEFAULT_CONFIG, p)).toBe(true);
    expect(statsOn(off, p)).toBe(false);
    expect(statsOn(off, { ...p, stats: true })).toBe(true);
    expect(statsOn(DEFAULT_CONFIG, { ...p, stats: false })).toBe(false);
    expect(statsOn(DEFAULT_CONFIG, { protocol: "telnet" } as Profile)).toBe(false);
    expect(statsOn(DEFAULT_CONFIG, null)).toBe(false);
  });
});
