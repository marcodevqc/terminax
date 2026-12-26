// Burner quick connect (ADR 0015): a host with no Profile, opened as a Burner Session.

import { useId, useState, type FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { useStore } from "@/store";
import { parseQuick } from "./model";

export const BURNER_NOTE = "Nothing is saved: no history, no Known Host, no password, no kept Transfer, no restore. Not covered: files you download on purpose, the server's logs and shell history, your clipboard, and the system's swap.";

function Form({ onClose }: { onClose: () => void }) {
  const id = useId();
  const [text, setText] = useState("");
  const [protocol, setProtocol] = useState<"ssh" | "telnet">("ssh");
  const [error, setError] = useState<string | null>(null);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    const p = parseQuick(text, protocol);
    if (typeof p === "string") return setError(p);
    onClose();
    // Telnet's plaintext warning still shows: a Burner Session is not a reason to skip it.
    useStore.getState().quickConnect(p);
  };
  return (
    <form onSubmit={submit} noValidate className="grid gap-[var(--space-md)]">
      <div className="grid grid-cols-[1fr_8rem] gap-[var(--space-sm)]">
        <div className="grid content-start gap-[var(--space-3xs)]">
          <label htmlFor={`${id}-to`} className="text-foreground">
            Connect to
          </label>
          <Input
            id={`${id}-to`}
            autoFocus
            value={text}
            onChange={(e) => (setText(e.target.value), setError(null))}
            placeholder="user@host:port"
            autoComplete="off"
            spellCheck={false}
            className="h-10 font-mono"
            aria-invalid={error ? true : undefined}
            aria-describedby={error ? `${id}-err` : `${id}-note`}
          />
        </div>
        <div className="grid content-start gap-[var(--space-3xs)]">
          <label htmlFor={`${id}-proto`} className="text-foreground">
            Protocol
          </label>
          <Select value={protocol} onValueChange={(v) => setProtocol(v as "ssh" | "telnet")}>
            <SelectTrigger id={`${id}-proto`} className="h-10! w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="ssh">SSH</SelectItem>
              <SelectItem value="telnet">Telnet</SelectItem>
            </SelectContent>
          </Select>
        </div>
      </div>
      {error ? (
        <p id={`${id}-err`} role="alert" className="text-[var(--color-error)]">
          {error}
        </p>
      ) : (
        <p id={`${id}-note`} className="text-muted-foreground">
          {BURNER_NOTE}
        </p>
      )}
      <DialogFooter>
        <Button type="button" variant="outline" onClick={onClose}>
          Cancel
        </Button>
        <Button type="submit">Connect as Burner</Button>
      </DialogFooter>
    </form>
  );
}

export function QuickConnect() {
  const open = useStore((s) => s.quick);
  const close = () => useStore.getState().setQuick(false);
  if (!open) return null;
  return (
    <Dialog open onOpenChange={(o) => !o && close()}>
      <DialogContent className="sm:max-w-[30rem]">
        <DialogHeader>
          <DialogTitle className="text-[length:var(--text-lg)]">Burner quick connect</DialogTitle>
          <DialogDescription>A one-off Session to a host with no Profile.</DialogDescription>
        </DialogHeader>
        <Form onClose={close} />
      </DialogContent>
    </Dialog>
  );
}
