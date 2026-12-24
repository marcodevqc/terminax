// Snippets in the UI (M6-02): the list from the Vault, the one being edited, and the one waiting
// for its variables. Running types through the Pane's paste path, so the paste guard and
// Broadcast Input apply as to any paste.

import { create } from "zustand";
import { snippetsList, snippetsSave } from "@/lib/ipc";
import { getHost } from "@/terminal/host";
import { useStore } from "@/store";
import { asks, fill, type Context, type Snippet } from "./model";
import { fillSteps, isMacro, Recorder, replay, steps, type Step } from "./macro";

type Snippets = {
  /** null while the Vault is locked. */
  list: Snippet[] | null;
  error: string | null;
  /** The editor is open on this Snippet (a new one has an id no saved Snippet has). */
  editing: Snippet | null;
  /** Waiting for its variables before it is typed into `paneId`; `ctx` is the Pane's values when
   * it was run, so the form shows and the text uses the same ones even if the Pane's change. */
  running: { snippet: Snippet; paneId: string; ctx: Context } | null;
  save: (list: Snippet[]) => Promise<boolean>;
  edit: (s: Snippet | null) => void;
  run: (s: Snippet, paneId?: string) => void;
  finish: (answers: Record<string, string> | null) => void;
  /** A Macro being recorded from a Pane's keys (M6-07). */
  recording: { paneId: string; lines: number } | null;
  record: (paneId: string) => void;
  /** Wait for what the cursor's line shows now before the next recorded line. */
  addWait: () => void;
  stopRecording: () => void;
  /** A Macro being replayed, and why the last one stopped early. */
  playing: { paneId: string; name: string; at: number; total: number; waiting: string | null } | null;
  macroError: string | null;
  stopMacro: () => void;
};

export const newSnippet = (body = ""): Snippet => ({ id: crypto.randomUUID(), name: "", body, tags: [], profiles: [], run: false, pinned: true });

/** What the Pane fills by itself (snippets/model.ts checks each value before typing it). */
export function paneContext(paneId: string): Context {
  const s = useStore.getState();
  const p = s.paneProfiles[paneId];
  const cwd = s.panes[paneId]?.cwd ?? undefined;
  return p ? { "profile.host": p.host, "profile.user": p.user, "profile.port": String(p.port), "profile.name": p.name, cwd } : { cwd };
}

const activePane = () => {
  const s = useStore.getState();
  const tab = s.tabs.find((t) => t.id === s.activeTab);
  return tab?.kind === "terminal" ? tab.activePane : null;
};

function type(snippet: Snippet, paneId: string, ctx: Context, answers: Record<string, string>) {
  if (isMacro(snippet.body)) void play(snippet, paneId, (text) => fill(text, answers, ctx));
  else getHost(paneId)?.paste(fill(snippet.body, answers, ctx), false, { enter: snippet.run });
}

let run = 0;
/** Types a Macro's lines into its Pane only (never broadcast: its waits watch this Pane). */
async function play(snippet: Snippet, paneId: string, fillText: (text: string) => string) {
  const me = ++run;
  let list: Step[];
  try {
    list = fillSteps(steps(snippet.body), fillText);
  } catch (e) {
    useSnippets.setState({ macroError: `${snippet.name}: ${e instanceof Error ? e.message : String(e)}` });
    return;
  }
  const at = (i: number, waiting: string | null) => useSnippets.setState({ playing: { paneId, name: snippet.name, at: i + 1, total: list.length, waiting } });
  useSnippets.setState({ macroError: null });
  try {
    await replay(list, {
      // Already seen in the editor and asked for in the run form: no paste guard per line.
      send: (line) => getHost(paneId)?.paste(line, true, { enter: true, solo: true }),
      waitFor: (text, ms) => getHost(paneId)?.waitFor(text, ms) ?? Promise.resolve(false),
      stopped: () => run !== me || !getHost(paneId),
      progress: (i, s) => at(i, "wait" in s ? s.wait : null),
    });
  } catch (e) {
    if (run === me) useSnippets.setState({ macroError: `${snippet.name}: ${e instanceof Error ? e.message : String(e)}` });
  } finally {
    if (run === me) useSnippets.setState({ playing: null });
  }
}

export const useSnippets = create<Snippets>((set, get) => ({
  list: null,
  error: null,
  editing: null,
  running: null,
  recording: null,
  playing: null,
  macroError: null,

  record(paneId) {
    const host = getHost(paneId);
    if (!host) return;
    get().stopRecording();
    const rec = new Recorder(() => host.cursorLine());
    const feed = rec.feed.bind(rec);
    // Count lines as they finish, for the status bar.
    rec.feed = (d) => {
      feed(d);
      set({ recording: { paneId, lines: rec.lines.length } });
    };
    host.recorder = rec;
    set({ recording: { paneId, lines: 0 } });
  },

  addWait() {
    const r = get().recording;
    const host = r && getHost(r.paneId);
    const text = host?.cursorLine().trim().slice(-40);
    if (!r || !host?.recorder || !text) return;
    host.recorder.wait(text);
    set({ recording: { ...r, lines: host.recorder.lines.length } });
  },

  stopRecording() {
    const r = get().recording;
    if (!r) return;
    const host = getHost(r.paneId);
    const body = host?.recorder?.body() ?? "";
    if (host) host.recorder = null;
    set({ recording: null });
    // Without a wait it is typed as one paste, each line with its Enter; waits can be added in
    // the editor as {{wait:text}} lines.
    if (body.trim()) set({ editing: { ...newSnippet(body), name: "Recorded Macro", pinned: false, run: true } });
  },

  stopMacro() {
    run++;
    set({ playing: null });
  },

  async save(list) {
    try {
      await snippetsSave(list);
      set({ list, error: null });
      return true;
    } catch (e) {
      set({ error: String(e) });
      return false;
    }
  },

  edit: (editing) => set({ editing }),

  run(snippet, paneId) {
    const id = paneId ?? activePane();
    if (!id) return;
    const ctx = paneContext(id);
    if (asks(snippet.body, ctx).length) set({ running: { snippet, paneId: id, ctx } });
    else type(snippet, id, ctx, {});
  },

  finish(answers) {
    const r = get().running;
    set({ running: null });
    if (r && answers) type(r.snippet, r.paneId, r.ctx, answers);
    else if (r) getHost(r.paneId)?.focus();
  },
}));

/** Load on unlock, forget on lock. */
export function startSnippets() {
  useStore.subscribe((s, prev) => {
    const open = !!s.vault?.unlocked;
    if (open === !!prev.vault?.unlocked) return;
    if (!open) {
      useSnippets.getState().stopRecording();
      useSnippets.getState().stopMacro();
      return useSnippets.setState({ list: null, editing: null, running: null, recording: null });
    }
    snippetsList()
      .then((list) => useSnippets.setState({ list, error: null }))
      .catch((e) => useSnippets.setState({ error: String(e) }));
  });
}
