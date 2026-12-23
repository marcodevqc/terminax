// Fuzzy matching for the command palette: the query's characters in order, anywhere in the text,
// scored so runs of consecutive characters and word starts ("pw1" → Prod-Web-1) win.

export type Match = { score: number; hits: number[] };

const SEPARATOR = /[\s\-_./@:]/;

/** Starts a word: the first character, after a separator, or an uppercase after a lowercase. */
function wordStart(t: string, j: number): boolean {
  if (j === 0) return true;
  const prev = t[j - 1]!;
  const cur = t[j]!;
  return SEPARATOR.test(prev) || (prev === prev.toLowerCase() && cur !== cur.toLowerCase());
}

const NONE = -1e9;

/** `null` when `text` does not contain the query's characters in order. Whitespace in the query is ignored. */
export function fuzzy(query: string, text: string): Match | null {
  const q = query.toLowerCase().replace(/\s+/g, "");
  if (!q) return { score: 0, hits: [] };
  const t = text.toLowerCase();
  const n = q.length;
  const m = t.length;
  if (n > m) return null;
  // best[i][j]: the best score with q[i] matched at t[j]; from[i][j]: where q[i - 1] was.
  const best = Array.from({ length: n }, () => new Float64Array(m).fill(NONE));
  const from = Array.from({ length: n }, () => new Int32Array(m).fill(-1));
  const gain = (j: number) => 1 + (wordStart(text, j) ? 8 : 0);
  for (let j = 0; j < m; j++) if (t[j] === q[0]) best[0]![j] = gain(j) - j * 0.01;
  for (let i = 1; i < n; i++) {
    const prev = best[i - 1]!;
    let run = NONE;
    let runAt = -1;
    for (let j = i; j < m; j++) {
      // The best place for q[i - 1] anywhere before j - 1 (a gap), kept as j moves on.
      if (j >= 2 && prev[j - 2]! > run) {
        run = prev[j - 2]!;
        runAt = j - 2;
      }
      if (t[j] !== q[i]) continue;
      // A run is worth as much as a word start, so "web" prefers prod-web over w-e-b.
      const together = prev[j - 1]! > NONE ? prev[j - 1]! + gain(j) + 8 : NONE;
      const apart = run > NONE ? run + gain(j) - 1 : NONE;
      if (together === NONE && apart === NONE) continue;
      if (together >= apart) {
        best[i]![j] = together;
        from[i]![j] = j - 1;
      } else {
        best[i]![j] = apart;
        from[i]![j] = runAt;
      }
    }
  }
  let end = -1;
  for (let j = 0; j < m; j++) if (best[n - 1]![j]! > NONE && (end < 0 || best[n - 1]![j]! > best[n - 1]![end]!)) end = j;
  if (end < 0) return null;
  const hits = new Array<number>(n);
  for (let i = n - 1, j = end; i >= 0; j = from[i]![j]!, i--) hits[i] = j;
  return { score: best[n - 1]![end]!, hits };
}
