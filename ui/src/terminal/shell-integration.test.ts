import { describe, expect, it } from "vitest";
import { isSafeLink, parseOsc133, parseOsc7, prettyPath } from "./shell-integration";

describe("OSC 7", () => {
  it("parses unix and windows paths", () => {
    expect(parseOsc7("file://box/home/me/my%20dir")).toBe("/home/me/my dir");
    expect(parseOsc7("file:///C:/Users/me")).toBe("C:/Users/me");
  });
  it("rejects non-file and garbage", () => {
    expect(parseOsc7("http://x/y")).toBeNull();
    expect(parseOsc7("not a url")).toBeNull();
    expect(parseOsc7("file://h/%E0%A4%A")).toBeNull();
  });
});

describe("OSC 133", () => {
  it("parses marks", () => {
    expect(parseOsc133("A")).toEqual({ kind: "prompt-start" });
    expect(parseOsc133("B")).toEqual({ kind: "command-start" });
    expect(parseOsc133("C")).toEqual({ kind: "command-executed" });
    expect(parseOsc133("D;2")).toEqual({ kind: "command-finished", exit: 2 });
    expect(parseOsc133("D")).toEqual({ kind: "command-finished", exit: null });
    expect(parseOsc133("Z")).toBeNull();
  });
});

describe("links", () => {
  it("allows only http(s)", () => {
    expect(isSafeLink("https://example.com/a?b")).toBe(true);
    expect(isSafeLink("http://example.com")).toBe(true);
    for (const bad of ["javascript:alert(1)", "file:///etc/passwd", "data:text/html,x", "vbscript:x", "ftp://x", "nonsense"]) {
      expect(isSafeLink(bad)).toBe(false);
    }
  });
});

describe("prettyPath", () => {
  it("abbreviates home only on a folder boundary", () => {
    expect(prettyPath("/home/me/src", "/home/me")).toBe("~/src");
    expect(prettyPath("/home/me", "/home/me")).toBe("~");
    expect(prettyPath("/home/meow", "/home/me")).toBe("/home/meow");
  });
});
