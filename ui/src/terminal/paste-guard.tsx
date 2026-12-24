import { useEffect, useRef } from "react";
import { Button } from "@/components/ui/button";
import { useStore } from "@/store";
import { getHost, type PasteRequest } from "./host";
import { pasteLines } from "./paste";
import { pasteQuestion } from "@/workspace/broadcast";

/** Asks before a multi-line paste, since each line may run as a command. Cancel has focus. */
export function PasteGuard({ paneId, req }: { paneId: string; req: PasteRequest }) {
  const { text, ...opts } = req;
  const cancel = useRef<HTMLButtonElement>(null);
  // `text` arrives already sanitized by TermHost.paste.
  const lines = pasteLines(text);
  const panes = getHost(paneId)?.receivers(opts.solo) ?? 1;
  const preview = lines.slice(0, 3).map((l) => (l.length > 80 ? l.slice(0, 80) + "…" : l));
  const done = (paste: boolean) => {
    useStore.getState().requestPaste(paneId, null);
    const host = getHost(paneId);
    if (paste) host?.paste(text, true, opts);
    else host?.focus();
  };

  useEffect(() => cancel.current?.focus(), []);

  return (
    <div
      role="alertdialog"
      aria-labelledby={`paste-title-${paneId}`}
      onKeyDown={(e) => e.key === "Escape" && done(false)}
      className="absolute inset-x-[var(--space-md)] top-[var(--space-md)] z-[var(--z-dropdown)] grid gap-[var(--space-sm)] rounded-[var(--radius-card)] border border-border bg-card p-[var(--space-md)] shadow-[var(--shadow-card)] animate-in fade-in-0 slide-in-from-top-1 duration-200 sm:left-auto sm:w-[30rem]"
    >
      <p id={`paste-title-${paneId}`} className="font-semibold text-foreground">
        {pasteQuestion(lines.length, panes)}
      </p>
      <p className="text-muted-foreground">Each line may run as a command as soon as it lands{panes > 1 ? ", in every Pane Broadcast Input reaches" : ""}.</p>
      <pre className="max-h-24 overflow-hidden rounded-[var(--radius-sm)] bg-background p-[var(--space-xs)] font-mono text-xs text-[var(--color-ink-2)]">
        {preview.join("\n")}
        {lines.length > 3 ? `\n… ${lines.length - 3} more` : ""}
      </pre>
      <div className="flex justify-end gap-[var(--space-xs)]">
        <Button ref={cancel} type="button" variant="outline" onClick={() => done(false)}>
          Cancel
        </Button>
        <Button type="button" onClick={() => done(true)}>
          Paste {lines.length} lines{panes > 1 ? ` into ${panes} Panes` : ""}
        </Button>
      </div>
    </div>
  );
}
