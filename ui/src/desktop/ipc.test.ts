import { describe, expect, it } from "vitest";
import { parseFrame } from "./ipc";

describe("parseFrame", () => {
  it("reads the little-endian header and keeps the RGBA rows", () => {
    const buf = new ArrayBuffer(8 + 2 * 1 * 4);
    const v = new DataView(buf);
    [3, 260, 2, 1].forEach((n, i) => v.setUint16(i * 2, n, true));
    new Uint8Array(buf, 8).set([1, 2, 3, 255, 4, 5, 6, 255]);
    const f = parseFrame(buf)!;
    expect([f.x, f.y, f.w, f.h]).toEqual([3, 260, 2, 1]);
    expect([...f.rgba]).toEqual([1, 2, 3, 255, 4, 5, 6, 255]);
  });

  it("drops a frame whose size does not match its header", () => {
    const buf = new ArrayBuffer(8 + 4);
    new DataView(buf).setUint16(4, 2, true);
    new DataView(buf).setUint16(6, 1, true);
    expect(parseFrame(buf)).toBeNull();
    expect(parseFrame(new ArrayBuffer(4))).toBeNull();
  });
});
