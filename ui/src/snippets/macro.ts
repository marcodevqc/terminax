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

/** The body as steps, split before anything is filled: each other line is typed with Enter. */
export function steps(body: string): Step[] {
  return body
    .replace(/\n$/, "")
    .split("\n")
    .map((l) => {
      const w = WAIT.exec(l.trim());
      return w ? { wait: w[1]! } : { send: l };
    });
}

/** Each step filled by `fill`. A value that would add a line or a control key (a newline in
 * an answer, a cwd from a hostile server) throws: replay skips the paste guard, so nothing
 * filled may change which keys are pressed. Keys recorded in the body itself stay. */
export function fillSteps(list: Step[], fill: (text: string) => string): Step[] {
  return list.map((s) => {
    const text = "send" in s ? s.send : s.wait;
    const out = fill(text);
    // Only the body's own keys: filling may add none.
    if (controls(out) !== controls(text)) throw new Error("A value holds a line break or control key: not typed");
    return "send" in s ? { send: out } : { wait: out };
  });
}
const controls = (s: string) => s.match(/[\x00-\x08\x0a-\x1f\x7f]/g)?.length ?? 0;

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
      if (c === "\r" || c === "\n") this.lines.push(this.judge());
      else if (c === "\x7f" || c === "\b") this.cur = this.cur.slice(0, -1);
      // Ctrl+C abandons the line, Ctrl+U clears it, Ctrl+W drops a word: as the shell does.
      else if (c === "\x03" || c === "\x15") this.reset();
      else if (c === "\x17") this.cur = this.cur.replace(/\S+\s*$/, "");
      else if (c === "\x1b" || (c < " " && c !== "\t")) {
        // Arrows, history and other editing keys: kept as typed.
        this.raw = true;
        this.cur += c;
      } else this.cur += c;
    }
  }

  private reset() {
    this.cur = "";
    this.raw = false;
  }

  /** Adds a wait for `text` before the next line. */
  wait(text: string) {
    if (text) this.lines.push(waitLine(text));
  }

  /** The line being typed as it is saved: `{{password}}` when the terminal did not show what
   * was typed (fails closed: with editing keys, their printable part must still show). */
  private judge(): string {
    const typed = this.cur;
    const printable = (this.raw ? plainText(typed) : typed).replace(/[\x00-\x1f\x7f]/g, "").trim();
    const secret = printable !== "" && !this.screen().includes(printable);
    this.reset();
    return secret ? "{{password}}" : typed.replace(/\{\{/g, "{{{{");
  }

  /** The Snippet body; an unfinished line is judged like a finished one. */
  body(): string {
    return (this.cur ? [...this.lines, this.judge()] : this.lines).join("\n");
  }
}

/** Escape codes out, so a wait matches the text as shown. */
export const plainText = (s: string) => s.replace(/\x1b\][^\x07\x1b]*(\x07|\x1b\\)|\x1b\[[0-?]*[ -/]*[@-~]|\x1b[@-_]/g, "");
