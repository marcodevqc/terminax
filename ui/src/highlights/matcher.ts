// The main thread's side of the matcher worker: one batch at a time, each with a time limit.
// A batch that overruns terminates the worker, turns off the rule it was running for this
// run of the app, and the next batch starts a new worker.

import type { Compiled, Hit } from "./model";

export type WorkerLike = { postMessage(m: { rules: Compiled[]; lines: string[] }): void; onmessage: ((e: { data: unknown }) => void) | null; terminate(): void };

/** The time a batch may take: generous, since a fast pattern takes microseconds a line. */
export const limitMs = (lines: number) => 250 + lines * 2;

type Job = { rules: Compiled[]; lines: string[]; done: (hits: Hit[]) => void };

export class Matcher {
  private worker: WorkerLike | null = null;
  private queue: Job[] = [];
  private busy = false;
  private slow = new Set<string>();

  constructor(
    private spawn: () => WorkerLike,
    private onSlow: (ruleId: string) => void,
  ) {}

  isSlow = (id: string) => this.slow.has(id);

  match(rules: Compiled[], lines: string[]): Promise<Hit[]> {
    const live = rules.filter((r) => !this.slow.has(r.id));
    if (!live.length || !lines.length) return Promise.resolve([]);
    return new Promise((done) => {
      this.queue.push({ rules: live, lines, done });
      this.next();
    });
  }

  private next() {
    if (this.busy) return;
    const job = this.queue.shift();
    if (!job) return;
    this.busy = true;
    const w = (this.worker ??= this.spawn());
    let running: string | null = null;
    const finish = (hits: Hit[]) => {
      clearTimeout(timer);
      w.onmessage = null;
      this.busy = false;
      job.done(hits);
      this.next();
    };
    const timer = setTimeout(() => {
      w.terminate();
      this.worker = null;
      if (running) {
        this.slow.add(running);
        this.onSlow(running);
      }
      finish([]);
    }, limitMs(job.lines.length));
    w.onmessage = (e) => {
      const d = e.data as { started?: string; hits?: Hit[] };
      if (d.started) running = d.started;
      else if (d.hits) finish(d.hits);
    };
    w.postMessage({ rules: job.rules, lines: job.lines });
  }
}
