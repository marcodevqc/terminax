// A Burner Session leaves nothing on disk (ADR 0015), and nothing else is kept outside the
// Vault: the webview's own storage is never used.
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const files = (dir: string): string[] =>
  readdirSync(dir).flatMap((n) => {
    const p = join(dir, n);
    return statSync(p).isDirectory() ? files(p) : /\.tsx?$/.test(n) && !n.endsWith(".test.ts") ? [p] : [];
  });

describe("web storage", () => {
  it("is never used: no localStorage, sessionStorage or IndexedDB", () => {
    const src = join(__dirname, "..");
    expect(files(src).length, "the scan sees the sources").toBeGreaterThan(50);
    const hits = files(src).filter((f) => /\b(localStorage|sessionStorage|indexedDB|IDBFactory)\b/.test(readFileSync(f, "utf8")));
    expect(hits).toEqual([]);
  });
});
