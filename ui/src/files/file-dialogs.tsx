import { useEffect, useId, useState } from "react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { sftpCount } from "./ipc";
import { formatMode, parseOctal, type Entry } from "./model";

/** Names what goes: one file, or a folder with how many items are in it once counted. */
export function DeleteDialog({ sftp, path, entry, onConfirm, onClose }: { sftp: number; path: string; entry: Entry; onConfirm: () => void; onClose: () => void }) {
  const dir = entry.kind === "dir";
  const [count, setCount] = useState<number | null | "counting">(dir ? "counting" : 0);
  useEffect(() => {
    if (!dir) return;
    let live = true;
    sftpCount(sftp, path).then(
      (n) => live && setCount(n),
      () => live && setCount(null),
    );
    return () => void (live = false);
  }, [dir, sftp, path]);

  const what = !dir
    ? "This file is deleted from the server. It does not go to a bin."
    : count === "counting"
      ? "Counting what is inside…"
      : count === null
        ? "The folder and everything in it are deleted from the server."
        : count === 0
          ? "The folder is empty."
          : `The folder and the ${count.toLocaleString()} ${count === 1 ? "item" : "items"} in it are deleted from the server.`;

  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="sm:max-w-[28rem]">
        <DialogHeader>
          <DialogTitle className="text-[length:var(--text-lg)] break-all">Delete {entry.name}?</DialogTitle>
          <DialogDescription aria-live="polite">{what}</DialogDescription>
        </DialogHeader>
        <p className="font-mono text-[length:var(--text-xs)] break-all text-muted-foreground">{path}</p>
        <DialogFooter>
          <Button type="button" variant="outline" onClick={onClose} autoFocus>
            Cancel
          </Button>
          <Button type="button" variant="destructive" disabled={count === "counting"} onClick={onConfirm}>
            Delete
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

const WHO = ["Owner", "Group", "Others"] as const;
const WHAT = [
  ["Read", 4],
  ["Write", 2],
  ["Run", 1],
] as const;

/** A read/write/run grid and the same as octal; either edits the other. */
export function PermissionsDialog({ entry, path, onApply, onClose }: { entry: Entry; path: string; onApply: (mode: number) => Promise<void>; onClose: () => void }) {
  const [mode, setMode] = useState(entry.mode ?? 0o644);
  const [octal, setOctal] = useState((entry.mode ?? 0o644).toString(8).padStart(3, "0"));
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const id = useId();

  const setBits = (m: number) => {
    setMode(m);
    setOctal(m.toString(8).padStart(3, "0"));
  };

  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="sm:max-w-[26rem]">
        <form
          onSubmit={(e) => {
            e.preventDefault();
            const m = parseOctal(octal);
            if (m === null) return setError("Three or four digits from 0 to 7, such as 644.");
            setBusy(true);
            onApply(m).then(onClose, (e) => (setBusy(false), setError(e instanceof Error ? e.message : String((e as { message?: string }).message ?? e))));
          }}
          className="grid gap-[var(--space-md)]"
        >
          <DialogHeader>
            <DialogTitle className="text-[length:var(--text-lg)] break-all">Permissions of {entry.name}</DialogTitle>
            <DialogDescription className="font-mono break-all">{path}</DialogDescription>
          </DialogHeader>
          <table className="w-full border-separate border-spacing-y-[var(--space-2xs)] text-sm">
            <thead>
              <tr className="text-muted-foreground">
                <th className="text-left font-normal" scope="col">
                  <span className="sr-only">Who</span>
                </th>
                {WHAT.map(([w]) => (
                  <th key={w} scope="col" className="w-16 font-normal">
                    {w}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {WHO.map((who, i) => (
                <tr key={who}>
                  <th scope="row" className="text-left font-normal">
                    {who}
                  </th>
                  {WHAT.map(([w, bit]) => {
                    const b = bit << (3 * (2 - i));
                    return (
                      <td key={w} className="text-center">
                        <input
                          type="checkbox"
                          aria-label={`${who}: ${w.toLowerCase()}`}
                          checked={(mode & b) !== 0}
                          onChange={(e) => setBits(e.target.checked ? mode | b : mode & ~b)}
                          className="size-4 accent-[var(--color-accent)] focus-visible:outline-2 focus-visible:outline-[var(--color-focus)]"
                        />
                      </td>
                    );
                  })}
                </tr>
              ))}
            </tbody>
          </table>
          <div className="flex items-center gap-[var(--space-sm)]">
            <label htmlFor={id} className="text-muted-foreground">
              Octal
            </label>
            <Input
              id={id}
              value={octal}
              inputMode="numeric"
              maxLength={4}
              aria-invalid={error !== null}
              aria-describedby={error ? `${id}-err` : undefined}
              className="w-20 font-mono"
              onChange={(e) => {
                setOctal(e.target.value);
                setError(null);
                const m = parseOctal(e.target.value);
                if (m !== null) setMode(m);
              }}
            />
            <span className="font-mono text-muted-foreground" aria-label="As ls shows it">
              {formatMode(mode, entry.kind)}
            </span>
          </div>
          {error && (
            <p id={`${id}-err`} role="alert" className="text-[var(--color-error)]">
              {error}
            </p>
          )}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={onClose}>
              Cancel
            </Button>
            <Button type="submit" disabled={busy}>
              {busy ? "Applying…" : "Apply"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
