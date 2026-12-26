// Remote files open in a local editor (M6-05): what each copy is doing, from the backend's
// events. The copy, the watching and the uploads are all the backend's.

import { Channel, invoke } from "@tauri-apps/api/core";
import { create } from "zustand";
import { inTauri } from "@/lib/ipc";
import { useStore } from "@/store";
import { paneLabel } from "./store";

export type Step = { state: "opening" } | { state: "editing" } | { state: "saving" } | { state: "saved"; at: number } | { state: "changed" } | { state: "failed"; reason: string } | { state: "closed" };
type Ev = { id: number; pane: string; name: string } & Step;
export type Edit = { id: number; pane: string; name: string; step: Step; savedAt: number | null; error: string | null };

type Edits = {
  list: Record<number, Edit>;
  /** Why the last one could not be opened, for the Pane it was meant for. */
  failed: { pane: string; text: string } | null;
};

export const useEdits = create<Edits>(() => ({ list: {}, failed: null }));

function apply(e: Ev) {
  useEdits.setState((s) => {
    const { id, pane, name, ...step } = e;
    const had = s.list[id];
    if (step.state === "closed") {
      const { [id]: _gone, ...list } = s.list;
      // Closed right after failing to open: keep why, since there is nothing left to show it on.
      const failed = had && !had.savedAt && had.step.state === "opening" && had.error ? { pane, text: had.error } : s.failed;
      return { list, failed };
    }
    const next: Edit = {
      id,
      pane,
      name,
      step,
      savedAt: step.state === "saved" ? step.at : (had?.savedAt ?? null),
      error: step.state === "failed" ? step.reason : step.state === "saved" ? null : (had?.error ?? null),
    };
    // A failure keeps the step it happened in, so "opening" can tell an open from a save failing.
    if (step.state === "failed" && had) next.step = had.step;
    return { list: { ...s.list, [id]: next } };
  });
}

export function startEdits() {
  if (!inTauri) return;
  const ch = new Channel<Ev>();
  ch.onmessage = apply;
  void invoke("edit_subscribe", { onEvent: ch });
}

/** Open `remote` from Pane `pane`'s File Session `sftpId` in the editor from Settings. */
export async function editFile(pane: string, sftpId: number, remote: string) {
  const { session, profile } = paneLabel(pane);
  const f = useStore.getState().config.files;
  useEdits.setState({ failed: null });
  if (!inTauri) return demo(pane, remote);
  await invoke<number>("edit_open", { pane, sftpId, session, profile, remote, editor: f.editor, editorArgs: f.editor_args });
}

export const editAnswer = (id: number, overwrite: boolean) => (inTauri ? invoke<void>("edit_answer", { id, overwrite }) : Promise.resolve(apply({ ...useEdits.getState().list[id]!, state: overwrite ? "saved" : "editing", at: Date.now() })));
export const editStop = (id: number) => (inTauri ? invoke<void>("edit_stop", { id }) : Promise.resolve(apply({ ...useEdits.getState().list[id]!, state: "closed" })));

let demoId = 0;
/** The browser preview has no files to open: walk through the states so the UI can be seen. */
function demo(pane: string, remote: string) {
  const id = ++demoId;
  const name = remote.split("/").pop() ?? remote;
  apply({ id, pane, name, state: "opening" });
  setTimeout(() => apply({ id, pane, name, state: "editing" }), 600);
  setTimeout(() => apply({ id, pane, name, state: "saved", at: Date.now() }), 1800);
  setTimeout(() => apply({ id, pane, name, state: "changed" }), 3500);
}

/** "12:03", in the user's own clock format. */
export const clock = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });

/** What the Pane says about its edits: "Editing nginx.conf, saved 12:03". */
export function describe(edits: Edit[]): string | null {
  if (!edits.length) return null;
  const e = edits.length === 1 ? edits[0]! : null;
  const what = e ? e.name : `${edits.length} files`;
  const last = Math.max(0, ...edits.map((x) => x.savedAt ?? 0));
  if (edits.some((x) => x.step.state === "saving")) return `Editing ${what}, saving…`;
  if (e?.step.state === "opening") return `Opening ${what}…`;
  return `Editing ${what}${last ? `, saved ${clock(last)}` : ""}`;
}
