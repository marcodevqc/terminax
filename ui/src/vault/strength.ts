// A rough guess at password strength for the meter. It is advice, not a gate: Argon2 does the
// real work, and the only hard rule (8 characters) lives in the backend.

export type Strength = { score: 0 | 1 | 2 | 3; label: string };

export function strength(pw: string): Strength {
  if (!pw) return { score: 0, label: "" };
  const chars = [...new Set(pw)].length;
  let pool = 0;
  if (/[a-z]/.test(pw)) pool += 26;
  if (/[A-Z]/.test(pw)) pool += 26;
  if (/[0-9]/.test(pw)) pool += 10;
  if (/[^a-zA-Z0-9]/.test(pw)) pool += 33;
  // Repeats ("aaaaaaaa") count once, so length alone cannot fake strength.
  const bits = Math.min([...pw].length, chars * 2) * Math.log2(Math.max(pool, 2));
  if ([...pw].length < 8 || bits < 45) return { score: 1, label: "Weak" };
  if (bits < 70) return { score: 2, label: "Fair" };
  return { score: 3, label: "Strong" };
}
