// The compose pane (M6-03): draft multi-line input under the active Tab, send it with Ctrl+Enter
// to this Pane or to every Pane Broadcast Input reaches. It goes through the Pane's paste path,
// so control characters are dropped and several lines into several Panes ask first.

import { useEffect, useId, useRef, useState } from "react";
import { create } from "zustand";
import { X } from "lucide-react";
import { Textarea } from "@/components/ui/textarea";
import { Button } from "@/components/ui/button";
import { useStore } from "@/store";
import { getHost } from "@/terminal/host";
import { paneIds } from "./layout";
import { shown } from "./broadcast";
import { remember, step, target } from "./compose";

export const useCompose = create<{ open: boolean; toggle: () => void }>((set) => ({
  open: false,
  toggle: () => set((s) => ({ open: !s.open })),
}));

// What was sent this run: module state, so closing the pane keeps it, and nothing saves it.
let history: string[] = [];

// Control characters other than tab and newline: the paste path drops them, so say so first.
const CONTROL = /[\x00-\x08\x0b-\x1f\x7f-\x9f]/;

export function ComposePane() {
  const open = useCompose((s) => s.open);
  const tab = useStore((s) => s.tabs.find((t) => t.id === s.activeTab));
  const paneId = tab?.kind === "terminal" ? tab.activePane : null;
  const picked = useStore((s) => (tab ? s.broadcast[tab.id] : undefined));
  const opts = useStore((s) => s.paneOpts);
  const chosen = tab?.kind === "terminal" && picked ? shown(picked, paneIds(tab.layout)) : [];
  const canBroadcast = !!paneId && !target(true, paneId, chosen).solo;
  const [text, setText] = useState("");
  const [toAll, setToAll] = useState(false);
  const [at, setAt] = useState(-1);
  const draft = useRef("");
  const ref = useRef<HTMLTextAreaElement>(null);
  const id = useId();

  useEffect(() => {
    if (open) ref.current?.focus();
  }, [open]);
  if (!open || !paneId) return null;
  const to = target(toAll, paneId, chosen);
  const all = !to.solo;
  // Every Pane the text reaches: one Burner among them keeps it out of the history.
  const burner = (all ? chosen : [paneId]).some((p) => !!opts[p]?.burner);

  const send = () => {
    const host = getHost(paneId);
    if (!host || !text) return;
    history = remember(history, text, burner);
    host.paste(text, false, { solo: to.solo });
    setText("");
    setAt(-1);
    ref.current?.focus(); // paste() focuses the terminal; keep writing here
  };
  const browse = (by: number) => {
    const next = step(at, by, history.length);
    if (next === at) return;
    if (at === -1) draft.current = text;
    setAt(next);
    setText(next === -1 ? draft.current : history[next]!);
  };

  return (
    <section aria-label="Compose" className="grid shrink-0 gap-[var(--space-2xs)] border-t border-border bg-card px-[var(--space-sm)] py-[var(--space-xs)]">
      <div className="flex flex-wrap items-center gap-x-[var(--space-md)] gap-y-[var(--space-3xs)]">
        <span className="font-semibold text-foreground">Compose</span>
        <div role="radiogroup" aria-label="Send to" className="flex items-center gap-[var(--space-sm)]">
          <label className="flex items-center gap-[var(--space-3xs)]">
            <input type="radio" name={`${id}-to`} checked={!all} onChange={() => setToAll(false)} className="accent-[var(--color-accent)]" />
            This Pane
          </label>
          <label className={`flex items-center gap-[var(--space-3xs)] ${canBroadcast ? "" : "text-muted-foreground"}`} title={canBroadcast ? undefined : "Turn on Broadcast Input in this Pane and another to send to several"}>
            <input type="radio" name={`${id}-to`} checked={all} disabled={!canBroadcast} onChange={() => setToAll(true)} className="accent-[var(--color-accent)]" />
            {canBroadcast ? `All ${chosen.length} Broadcast Panes` : "Broadcast Panes"}
          </label>
        </div>
        <span aria-live="polite" className="sr-only">
          Sending to {all ? `${chosen.length} Panes` : "this Pane"}
        </span>
        <span className="ml-auto text-[length:var(--text-xs)] text-muted-foreground">Ctrl+Enter sends · Ctrl+↑↓ history{burner ? " (off: Burner)" : ""}</span>
        <Button size="icon" variant="ghost" className="size-6" aria-label="Close compose" onClick={() => (useCompose.getState().toggle(), getHost(paneId)?.focus())}>
          <X aria-hidden />
        </Button>
      </div>
      <Textarea
        ref={ref}
        aria-label="Text to send"
        aria-describedby={CONTROL.test(text) ? `${id}-ctl` : undefined}
        value={text}
        spellCheck={false}
        rows={3}
        onChange={(e) => (setText(e.target.value), setAt(-1))}
        onKeyDown={(e) => {
          if (e.key === "Enter" && e.ctrlKey) {
            e.preventDefault();
            send();
          } else if (e.ctrlKey && !e.shiftKey && (e.key === "ArrowUp" || e.key === "ArrowDown")) {
            e.preventDefault();
            browse(e.key === "ArrowUp" ? 1 : -1);
          } else if (e.key === "Escape") {
            e.preventDefault();
            getHost(paneId)?.focus();
          }
        }}
        className="max-h-48 font-mono"
      />
      {CONTROL.test(text) && (
        <p id={`${id}-ctl`} className="text-[var(--color-warning,var(--color-accent))]">
          It holds control characters; they are left out when it is sent.
        </p>
      )}
    </section>
  );
}
