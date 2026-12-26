// One matcher worker for every Pane; started on first use.

import { Matcher, type WorkerLike } from "./matcher";
import { markSlow } from "./store";

let m: Matcher | null = null;
export const matcher = () => (m ??= new Matcher(() => new Worker(new URL("./matcher.worker.ts", import.meta.url), { type: "module" }) as unknown as WorkerLike, markSlow));
