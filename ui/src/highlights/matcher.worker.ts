// Runs highlight and trigger patterns off the main thread: if one never finishes, the app
// terminates this worker and the Pane keeps going.

import { runBatch, type Compiled } from "./model";

self.onmessage = (e: MessageEvent<{ rules: Compiled[]; lines: string[] }>) => {
  const hits = runBatch(e.data.rules, e.data.lines, (id) => self.postMessage({ started: id }));
  self.postMessage({ hits });
};
