import { describe, expect, it } from "vitest";
import { toDesktop, wheelStep } from "./input";

describe("toDesktop", () => {
  const rect = { left: 100, top: 50, width: 640, height: 400 };
  it("scales a point on a canvas drawn at half size", () => {
    expect(toDesktop(100 + 320, 50 + 200, rect, 1280, 800)).toEqual({ x: 640, y: 400 });
  });
  it("is the identity at 1:1 and clamps outside the desktop", () => {
    expect(toDesktop(110, 60, { ...rect, width: 1280, height: 800 }, 1280, 800)).toEqual({ x: 10, y: 10 });
    expect(toDesktop(0, 10_000, rect, 1280, 800)).toEqual({ x: 0, y: 799 });
  });
});

describe("wheelStep", () => {
  it("turns a mouse notch into 120 units, down as negative", () => {
    expect(wheelStep(0, { deltaX: 0, deltaY: 100, deltaMode: 0 })).toEqual({ vertical: true, units: -120, carry: 0 });
    expect(wheelStep(0, { deltaX: 0, deltaY: -3, deltaMode: 1 }).units).toBe(120);
  });
  it("keeps a trackpad's small steps until they make a notch", () => {
    let s = wheelStep(0, { deltaX: 0, deltaY: -40, deltaMode: 0 });
    expect(s.units).toBe(0);
    s = wheelStep(s.carry, { deltaX: 0, deltaY: -70, deltaMode: 0 });
    expect(s.units).toBe(120);
    expect(s.carry).toBeCloseTo(12);
  });
  it("sends horizontal scrolls as such and caps a fling at ten notches", () => {
    expect(wheelStep(0, { deltaX: 100, deltaY: 10, deltaMode: 0 })).toMatchObject({ vertical: false, units: 120 });
    expect(wheelStep(0, { deltaX: 0, deltaY: 5000, deltaMode: 0 }).units).toBe(-1200);
  });
});
