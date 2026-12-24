// The status bar's Forwards: each forward of the active Session, its state and connections, with
// stop, start and remove, and "Add for this Session" (ADR 0017).

import { useEffect, useRef, useState } from "react";
import { Plus, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { forwardAdd, forwardRemove, forwardSet, type ForwardStatus } from "@/lib/ipc";
import { forwardError, forwardText, type Forward } from "@/profiles/model";
import { ForwardRow } from "@/profiles/route-fields";
import { useStore } from "@/store";

const STATE: Record<ForwardStatus["state"], string> = { starting: "starting", listening: "listening", stopped: "stopped", failed: "failed" };

/** Opens the popover's add form from the command palette. */
export const ADD_FORWARD = "terminax:add-forward";

function Row({ session, s, onRemoved }: { session: number; s: ForwardStatus; onRemoved: () => void }) {
  const [error, setError] = useState<string | null>(null);
  const act = (p: Promise<unknown>) => p.then(() => setError(null), (e) => setError(String(e)));
  const on = s.state === "listening" || s.state === "starting";
  return (
    <li className="grid gap-[var(--space-3xs)] border-b border-border py-[var(--space-xs)] last:border-0">
      <div className="flex items-center gap-[var(--space-xs)]">
        <span aria-hidden className={`size-2 shrink-0 rounded-full ${s.state === "failed" ? "bg-[var(--color-error)]" : s.state === "listening" ? "bg-[var(--color-success)]" : "bg-[var(--color-rule)]"}`} />
        <span className="min-w-0 flex-1 truncate font-mono text-foreground">{forwardText(s.forward)}</span>
        <span className="shrink-0 text-muted-foreground tabular-nums">
          {STATE[s.state]}
          {s.state === "listening" ? ` · ${s.connections} ${s.connections === 1 ? "connection" : "connections"}` : ""}
        </span>
      </div>
      {s.state === "failed" && <p className="text-[var(--color-error)]">{s.reason}</p>}
      {error && <p className="text-[var(--color-error)]">{error}</p>}
      <div className="flex gap-[var(--space-2xs)]">
        <Button size="sm" variant="outline" onClick={() => act(forwardSet(session, s.id, !on))}>
          {on ? "Stop" : "Start"}
        </Button>
        <Button size="sm" variant="ghost" aria-label={`Remove ${forwardText(s.forward)}`} onClick={() => act(forwardRemove(session, s.id).then(onRemoved))}>
          <Trash2 aria-hidden /> Remove
        </Button>
      </div>
    </li>
  );
}

export function ForwardsPopover({ paneId, className }: { paneId: string; className: string }) {
  const session = useStore((s) => s.panes[paneId]?.session ?? null);
  const forwards = useStore((s) => s.panes[paneId]?.forwards);
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState<Forward | null>(null);
  const [tried, setTried] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const list = Object.values(forwards ?? {});
  const failed = list.filter((f) => f.state === "failed").length;

  // What a screen reader hears: a forward that starts listening or fails.
  const [spoken, setSpoken] = useState("");
  const last = useRef<Record<number, string>>({});
  useEffect(() => {
    const said: string[] = [];
    for (const f of list) {
      if (last.current[f.id] !== f.state && (f.state === "listening" || f.state === "failed")) said.push(`Forward ${forwardText(f.forward)} ${f.state === "failed" ? `failed: ${f.reason}` : "is listening"}`);
      last.current[f.id] = f.state;
    }
    if (said.length) setSpoken(said.join(". "));
  }, [forwards]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    const add = () => {
      setOpen(true);
      setDraft({ kind: "local", listenPort: NaN, allInterfaces: false, targetHost: "localhost", targetPort: NaN });
    };
    window.addEventListener(ADD_FORWARD, add);
    return () => window.removeEventListener(ADD_FORWARD, add);
  }, []);

  if (session === null) return null;
  const forget = (id: number) => {
    const { [id]: _gone, ...rest } = useStore.getState().panes[paneId]?.forwards ?? {};
    useStore.getState().setPaneInfo(paneId, { forwards: rest });
  };
  const add = async () => {
    setTried(true);
    if (!draft || forwardError(draft)) return;
    try {
      await forwardAdd(session, draft);
      setDraft(null);
      setTried(false);
      setError(null);
    } catch (e) {
      setError(String(e));
    }
  };

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button type="button" className={`${className} hover:bg-secondary hover:text-foreground focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-[var(--color-focus)]`} aria-label={`${list.length} port forwards${failed ? `, ${failed} failed` : ""}. Show them`}>
          {failed > 0 && <span aria-hidden className="size-1.5 rounded-full bg-[var(--color-error)]" />}
          <span className="tabular-nums">{list.length ? `${list.length} ${list.length === 1 ? "forward" : "forwards"}` : "Forwards"}</span>
          <span className="sr-only" aria-live="polite">
            {spoken}
          </span>
        </button>
      </PopoverTrigger>
      <PopoverContent align="end" aria-label="Port forwards" className="grid w-[min(34rem,calc(100vw-1rem))] gap-[var(--space-sm)] text-[length:var(--text-sm)]">
        <h2 className="font-semibold text-foreground">Port forwards</h2>
        {list.length ? (
          <ul className="m-0 grid list-none p-0">
            {list.map((f) => (
              <Row key={f.id} session={session} s={f} onRemoved={() => forget(f.id)} />
            ))}
          </ul>
        ) : (
          <p className="text-muted-foreground">None for this Session. Forwards saved on the Profile start after each login.</p>
        )}
        {draft ? (
          <form
            className="grid gap-[var(--space-xs)]"
            onSubmit={(e) => {
              e.preventDefault();
              void add();
            }}
          >
            <ForwardRow f={draft} shown={tried} label="New forward" onChange={setDraft} />
            {error && <p className="text-[var(--color-error)]">{error}</p>}
            <div className="flex gap-[var(--space-xs)]">
              <Button type="submit" size="sm">
                Start forward
              </Button>
              <Button type="button" size="sm" variant="outline" onClick={() => (setDraft(null), setTried(false), setError(null))}>
                Cancel
              </Button>
            </div>
            <p className="text-[length:var(--text-xs)] text-muted-foreground">For this Session only; add it to the Profile to keep it.</p>
          </form>
        ) : (
          <Button size="sm" variant="outline" className="justify-self-start" onClick={() => setDraft({ kind: "local", listenPort: NaN, allInterfaces: false, targetHost: "localhost", targetPort: NaN })}>
            <Plus aria-hidden /> Add for this Session
          </Button>
        )}
      </PopoverContent>
    </Popover>
  );
}
