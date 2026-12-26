// The files a Pane has open in an editor (M6-05): a strip in its File Panel, and the question
// asked when the server's file changed under a save.

import { useShallow } from "zustand/react/shallow";
import { FilePen, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { clock, editAnswer, editStop, useEdits } from "./edits";

export function EditStrip({ paneId }: { paneId: string }) {
  const edits = useEdits(useShallow((s) => Object.values(s.list).filter((e) => e.pane === paneId)));
  const failed = useEdits((s) => (s.failed?.pane === paneId ? s.failed.text : null));
  if (!edits.length && !failed) return null;
  return (
    <section aria-label="Files open in an editor" className="grid gap-[var(--space-3xs)] border-b border-border px-[var(--space-sm)] py-[var(--space-2xs)]">
      {failed && (
        <p role="alert" className="flex items-start justify-between gap-[var(--space-xs)] text-[var(--color-error)]">
          <span>Could not open it for editing: {failed}</span>
          <Button size="icon" variant="ghost" className="size-6 shrink-0" aria-label="Dismiss" onClick={() => useEdits.setState({ failed: null })}>
            <X aria-hidden />
          </Button>
        </p>
      )}
      <ul className="m-0 grid list-none gap-[var(--space-3xs)] p-0" aria-live="polite">
        {edits.map((e) => (
          <li key={e.id} className="flex min-w-0 items-center gap-[var(--space-xs)]">
            <FilePen className="size-3.5 shrink-0 text-[var(--color-accent)]" aria-hidden />
            <span className="min-w-0 flex-1 truncate">
              <span className="font-mono text-foreground">{e.name}</span>{" "}
              <span className={e.error ? "text-[var(--color-error)]" : "text-muted-foreground"}>
                {e.error
                  ? `not saved: ${e.error}`
                  : e.step.state === "opening"
                    ? "opening…"
                    : e.step.state === "saving"
                      ? "saving…"
                      : e.step.state === "changed"
                        ? "changed on the server"
                        : e.savedAt
                          ? `saved ${clock(e.savedAt)}`
                          : "open in your editor"}
              </span>
            </span>
            <Button size="sm" variant="ghost" className="h-6 px-2" onClick={() => void editStop(e.id)} aria-label={`Stop editing ${e.name}`}>
              Stop
            </Button>
          </li>
        ))}
      </ul>
    </section>
  );
}

/** Asked when a save would overwrite a file someone changed on the server since. */
export function EditChanged() {
  const e = useEdits((s) => Object.values(s.list).find((x) => x.step.state === "changed"));
  if (!e) return null;
  return (
    <Dialog open onOpenChange={(o) => !o && void editAnswer(e.id, false)}>
      <DialogContent className="sm:max-w-[30rem]">
        <DialogHeader>
          <DialogTitle className="text-[length:var(--text-lg)]">{e.name} changed on the server</DialogTitle>
          <DialogDescription>Someone or something changed it since you opened it{e.savedAt ? " or last saved it" : ""}. Your save would replace those changes.</DialogDescription>
        </DialogHeader>
        <DialogFooter>
          <Button variant="outline" autoFocus onClick={() => void editAnswer(e.id, false)}>
            Keep the server’s
          </Button>
          <Button onClick={() => void editAnswer(e.id, true)}>Overwrite with mine</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
