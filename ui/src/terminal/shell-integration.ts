// Shell integration escape sequences: OSC 7 (current folder) and OSC 133 (prompt marks).

/** Parse an OSC 7 payload (`file://host/path`) into a local path, or null. */
export function parseOsc7(data: string): string | null {
  let url: URL;
  try {
    url = new URL(data);
  } catch {
    return null;
  }
  if (url.protocol !== "file:") return null;
  let path: string;
  try {
    path = decodeURIComponent(url.pathname);
  } catch {
    return null;
  }
  // Windows shells send file:///C:/Users/...
  if (/^\/[A-Za-z]:\//.test(path)) path = path.slice(1);
  return path || null;
}

export type Osc133 =
  | { kind: "prompt-start" } // A
  | { kind: "command-start" } // B
  | { kind: "command-executed" } // C
  | { kind: "command-finished"; exit: number | null }; // D[;exit]

export function parseOsc133(data: string): Osc133 | null {
  const [cmd, arg] = data.split(";");
  switch (cmd) {
    case "A":
      return { kind: "prompt-start" };
    case "B":
      return { kind: "command-start" };
    case "C":
      return { kind: "command-executed" };
    case "D": {
      const n = arg === undefined || arg === "" ? null : Number(arg);
      return { kind: "command-finished", exit: n === null || Number.isNaN(n) ? null : n };
    }
    default:
      return null;
  }
}

/** Show `path` with the home folder as `~`. */
export function prettyPath(path: string, home: string | null): string {
  if (home && (path === home || path.startsWith(home.endsWith("/") ? home : home + "/"))) return "~" + path.slice(home.replace(/\/$/, "").length);
  return path;
}

/** Only http and https links are ever opened from terminal output. */
export function isSafeLink(uri: string): boolean {
  try {
    const u = new URL(uri);
    return u.protocol === "http:" || u.protocol === "https:";
  } catch {
    return false;
  }
}
