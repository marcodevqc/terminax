import { describe, expect, it } from "vitest";
import { deviceGone } from "./serial-wait";

describe("deviceGone", () => {
  it("is true only for an unplugged port, as the backend words it", () => {
    expect(deviceGone({ kind: "other", reason: "/dev/ttyUSB0 is not there. Is the device plugged in?" })).toBe(true);
    expect(deviceGone({ kind: "other", reason: "No permission to open /dev/ttyUSB0." })).toBe(false);
    expect(deviceGone("COM3 is in use by another program.")).toBe(false);
  });
});
