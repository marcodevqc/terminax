// Highlights and triggers on one Pane (M6-04). Highlights are worked out for the rows on screen
// only, as they are drawn, so a flood of output costs one screenful a frame however fast it
// comes. Triggers read each finished line once, from a marker that follows the output.
// The main screen only: full-screen programs (an editor, a pager) draw their own colours.

import type { IBufferCellPosition, IMarker, Terminal } from "@xterm/xterm";
import { compile, completeLines, MAX_LINE, MAX_WRAP, segments, type Compiled, type Highlight, type Hit, type Row, type Trigger } from "./model";
import { matcher } from "./shared";

/** Lines waiting for the trigger worker; past this, the oldest are dropped. */
const MAX_PENDING = 5000;
const BATCH = 500;
const CACHE = 4000;
const MAX_DECORATIONS = 600;

export type PaneSet = { highlights: Highlight[]; triggers: Trigger[] };
const compiled = (r: Highlight | Trigger): Compiled => ({ id: r.id, ...compile(r) });

export class PaneRules {
  private marks: IMarker[] = [];
  private cache = new Map<string, Hit[]>();
  private rulesKey = "";
  private shown = "";
  private painting = false;
  private mark: IMarker | null = null;
  private pending: string[] = [];
  private reading = false;
  private disposed = false;
  private subs: { dispose(): void }[];

  constructor(
    private term: Terminal,
    private rules: () => PaneSet,
    private fire: (t: Trigger, line: string) => void,
    private background: () => string,
  ) {
    this.subs = [term.onRender(() => this.paint()), term.onWriteParsed(() => this.read())];
  }

  dispose() {
    this.disposed = true;
    this.subs.forEach((s) => s.dispose());
    this.clear();
    this.mark?.dispose();
  }

  private get buf() {
    return this.term.buffer.active;
  }

  private row = (i: number): Row | undefined => {
    const l = this.buf.getLine(i);
    // Keep a wrapped row's trailing blanks: they are part of the line it continues.
    return l && { text: l.translateToString(!this.buf.getLine(i + 1)?.isWrapped), wrapped: l.isWrapped };
  };

  private markAt(row: number): IMarker | null {
    return this.term.registerMarker(row - (this.buf.baseY + this.buf.cursorY)) ?? null;
  }

  // Highlights

  private paint() {
    const hl = this.rules().highlights;
    const key = hl.map((h) => `${h.id}\0${h.pattern}\0${h.regex}\0${h.ignoreCase}\0${h.color}\0${h.style}`).join("\n");
    if (key !== this.rulesKey) {
      this.rulesKey = key;
      this.cache.clear();
      this.shown = "";
    }
    if (!hl.length || this.buf.type !== "normal") {
      if (this.marks.length) this.clear();
      this.shown = "";
      return;
    }
    const top = this.buf.viewportY;
    let start = top;
    while (start > 0 && top - start < MAX_WRAP && this.buf.getLine(start)?.isWrapped) start--;
    // Every line on screen, the one being written too.
    const lines: string[] = [];
    const firsts: number[] = [];
    for (let i = start; i < top + this.term.rows; i++) {
      const r = this.row(i);
      if (!r) break;
      if (r.wrapped && lines.length) lines[lines.length - 1] = (lines[lines.length - 1]! + r.text).slice(0, MAX_LINE);
      else lines.push(r.text.slice(0, MAX_LINE)), firsts.push(i);
    }
    const sig = `${top}\n${lines.join("\n")}`;
    if (sig === this.shown || this.painting) return;
    const missing = [...new Set(lines.filter((t) => t.trim() && !this.cache.has(t)))];
    if (!missing.length) return this.draw(sig, firsts, lines, hl);
    this.painting = true;
    void matcher()
      .match(hl.map(compiled), missing)
      .then((hits) => {
        this.painting = false;
        if (this.disposed || key !== this.rulesKey) return;
        const by = new Map<string, Hit[]>(missing.map((t) => [t, []]));
        for (const h of hits) by.get(missing[h.line]!)!.push(h);
        for (const [t, h] of by) this.cache.set(t, h);
        if (this.cache.size > CACHE) [...this.cache.keys()].slice(0, this.cache.size - CACHE).forEach((k) => this.cache.delete(k));
        this.paint();
      });
  }

  private clear() {
    this.marks.forEach((m) => m.dispose());
    this.marks = [];
  }

  private draw(sig: string, firsts: number[], lines: string[], hl: Highlight[]) {
    this.shown = sig;
    this.clear();
    const byId = new Map(hl.map((h) => [h.id, h]));
    const bg = this.background();
    lines.forEach((text, i) => {
      const hits = this.cache.get(text);
      const row0 = firsts[i];
      if (!hits?.length || row0 === undefined) return;
      const cells = this.cells(row0);
      for (const h of hits) {
        const rule = byId.get(h.rule);
        if (!rule) continue;
        for (const seg of segments(cells, h.start, h.end)) {
          if (this.marks.length >= MAX_DECORATIONS) return;
          const marker = this.markAt(seg.y);
          if (!marker) continue;
          this.marks.push(marker);
          this.term.registerDecoration(
            rule.style === "background"
              ? { marker, x: seg.x, width: seg.width, backgroundColor: rule.color, foregroundColor: bg }
              : { marker, x: seg.x, width: seg.width, foregroundColor: rule.color },
          );
        }
      }
    });
  }

  /** The cell under each character of the line starting at `row0` (a wide character takes two). */
  private cells(row0: number): (IBufferCellPosition & { w: number })[] {
    const out: (IBufferCellPosition & { w: number })[] = [];
    const cell = this.buf.getNullCell();
    let y = row0;
    do {
      const line = this.buf.getLine(y);
      if (!line) break;
      for (let x = 0; x < line.length; x++) {
        const c = line.getCell(x, cell);
        if (!c || c.getWidth() === 0) continue;
        const n = c.getChars().length || 1;
        for (let k = 0; k < n; k++) out.push({ x, y, w: c.getWidth() });
      }
      y++;
    } while (out.length < MAX_LINE && this.buf.getLine(y)?.isWrapped);
    return out;
  }

  // Triggers

  private read() {
    if (this.buf.type !== "normal") return;
    const cursor = this.buf.baseY + this.buf.cursorY;
    if (!this.rules().triggers.length) {
      // Nothing to read; when a trigger is added it starts from the output after it.
      this.mark?.dispose();
      this.mark = null;
      return;
    }
    if (!this.mark || this.mark.isDisposed || this.mark.line < 0) {
      let start = cursor;
      while (start > 0 && cursor - start < MAX_WRAP && this.buf.getLine(start)?.isWrapped) start--;
      this.mark = this.markAt(start);
      return;
    }
    const { lines, next } = completeLines(this.row, this.mark.line, cursor);
    if (next !== this.mark.line) {
      this.mark.dispose();
      this.mark = this.markAt(next);
    }
    for (const l of lines) if (l.trim()) this.pending.push(l);
    if (this.pending.length > MAX_PENDING) this.pending.splice(0, this.pending.length - MAX_PENDING);
    void this.check();
  }

  private async check() {
    if (this.reading || !this.pending.length) return;
    this.reading = true;
    const batch = this.pending.splice(0, BATCH);
    const triggers = this.rules().triggers;
    const hits = await matcher().match(triggers.map(compiled), batch);
    this.reading = false;
    if (this.disposed) return;
    const byId = new Map(triggers.map((t) => [t.id, t]));
    const fired = new Set<string>();
    for (const h of hits) {
      const k = `${h.rule}:${h.line}`;
      const t = byId.get(h.rule);
      if (fired.has(k) || !t) continue;
      fired.add(k);
      this.fire(t, batch[h.line]!);
    }
    void this.check();
  }
}

