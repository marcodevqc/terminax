import { describe, expect, it } from "vitest";
import { strength } from "./strength";

describe("strength", () => {
  it("rates short and repetitive passwords weak", () => {
    expect(strength("abc").label).toBe("Weak");
    expect(strength("aaaaaaaaaaaaaaaa").label).toBe("Weak");
    expect(strength("password").label).toBe("Weak");
  });
  it("rewards length and variety", () => {
    expect(strength("Tr0ub4dor&3x").score).toBeGreaterThanOrEqual(2);
    expect(strength("correct horse battery staple").label).toBe("Strong");
  });
  it("is empty for no input", () => {
    expect(strength("").score).toBe(0);
  });
});
