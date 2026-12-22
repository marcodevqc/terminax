import { describe, expect, it } from "vitest";
import { pasteLines, pastePayload, sanitizePaste } from "./paste";

describe("sanitizePaste", () => {
  it("strips the bracketed-paste escape and other controls", () => {
    const evil = "ls\x1b[201~rm -rf ~\r\x07\x9b31m";
    const clean = sanitizePaste(evil);
    expect(clean).not.toMatch(/[\x1b\x07\x9b]/);
    expect(clean).toBe("ls[201~rm -rf ~\n31m");
  });

  it("keeps tabs, newlines and ordinary unicode", () => {
    expect(sanitizePaste("a\tb\nc é 漢 😀")).toBe("a\tb\nc é 漢 😀");
  });

  it("normalises CRLF and bare CR so the line count is honest", () => {
    expect(pasteLines(sanitizePaste("one\rtwo\r\nthree"))).toEqual(["one", "two", "three"]);
  });
});

describe("pastePayload", () => {
  it("never lets a single line run by itself", () => {
    expect(pastePayload("make install\n")).toBe("make install");
  });
  it("keeps multi-line text intact", () => {
    expect(pastePayload("a\nb\n")).toBe("a\nb\n");
  });
});
