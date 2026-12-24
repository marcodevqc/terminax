// Macros (M6-07): Snippets recorded from what was typed into a Pane, replayed line by line.
// A line `{{wait:text}}` waits for `text` in the Pane's output before the next line is typed.
// Keys only are recorded, never output; a line typed while the terminal did not echo it (a
// password prompt) is saved as `{{password}}`, asked for at replay.

export const WAIT_MS = 15_000;
const WAIT = /^\{\{wait:(.+)\}\}$/;

export type Step = { send: string } | { wait: string };

/** A body with at least one wait line replays line by line. */
export const isMacro = (body: string) => body.split("\n").some((l) => WAIT.test(l.trim()));

export const waitLine = (text: string) => `{{wait:${text.replace(/\}\}/g, "} }").replace(/\n/g, " ")}}}`;

/** The filled body as steps: each other line is typed with Enter after it. */
export function steps(filled: string): Step[] {
  return filled
    .replace(/\n$/, "")
    .split("\n")
    .map((l) => {
      const w = WAIT.exec(l.trim());
      return w ? { wait: w[1]! } : { send: l };
    });
}

export type Io = {
  send: (line: string) => void;
  /** Resolves true once `text` shows in output written after the call, false after `ms`. */
  waitFor: (text: string, ms: number) => Promise<boolean>;
  /** Asked between steps; true stops the replay. */
  stopped: () => boolean;
  progress?: (at: number, step: Step) => void;
};

/** Types the steps, waiting where asked. Throws when a wait times out. */
export async function replay(list: Step[], io: Io, ms = WAIT_MS): Promise<void> {
  for (const [i, s] of list.entries()) {
    if (io.stopped()) return;
    io.progress?.(i, s);
    if ("send" in s) io.send(s.send);
    else if (!(await io.waitFor(s.wait, ms))) throw new Error(`“${s.wait}” did not appear within ${Math.round(ms / 1000)} s`);
  }
}

/** Collects typed keys into lines. `screen` reads the cursor's line as the terminal shows it,
 * to tell whether what was typed echoed. */
export class Recorder {
  lines: string[] = [];
  private cur = "";
  private raw = false;

  constructor(private screen: () => string) {}

  feed(data: string) {
    for (const c of data) {
      if (c === "\r" || c === "\n") this.endLine();
      else if (c === "\x7f" || c === "\b") this.cur = this.cur.slice(0, -1);
      else if (c === "\x1b" || (c < " " && c !== "\t")) {
        // Arrows, history and other editing keys: kept as typed, never judged a password.
        this.raw = true;
        this.cur += c;
      } else this.cur += c;
    }
  }

  /** Adds a wait for `text` before the next line. */
  wait(text: string) {
    if (text) this.lines.push(waitLine(text));
  }

  private endLine() {
    const typed = this.cur;
    const shown = this.screen();
    const secret = typed.trim() !== "" && !this.raw && !shown.includes(typed.trim());
    this.lines.push(secret ? "{{password}}" : typed.replace(/\{\{/g, "{{{{"));
    this.cur = "";
    this.raw = false;
  }

  /** The Snippet body; an unfinished line is kept as typed. */
  body(): string {
    const all = this.cur ? [...this.lines, this.cur] : this.lines;
    return all.join("\n");
  }
}

/** Escape codes out, so a wait matches the text as shown. */
export const plainText = (s: string) => s.replace(/\x1b\][^\x07\x1b]*(\x07|\x1b\\)|\x1b\[[0-?]*[ -/]*[@-~]|\x1b[@-_]/g, "");
