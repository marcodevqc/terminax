// "Import Profiles" (M4-06): pick a source, review the plan, import in one Vault edit.

import { useEffect, useId, useMemo, useRef, useState } from "react";
import { open as pickNative } from "@tauri-apps/plugin-dialog";
import { AppWindow, Check, ChevronRight, FileText, Info, KeyRound, LoaderCircle, Monitor, TriangleAlert } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { inTauri } from "@/lib/ipc";
import { useStore } from "@/store";
import { groupLogins } from "./model";
import { address, byFolder, importApply, importPreview, initialSelection, isWindows, keysInUse, withJumps, withoutJumps, type KeyFile, type Preview, type Source, type Summary } from "./import";
import { protocolTag } from "./model";

const LABEL: Record<Source, string> = { "putty-file": "PuTTY", "putty-registry": "PuTTY", "ssh-config": "ssh config", moba: "MobaXterm" };

type Step = { kind: "choose" } | { kind: "preview"; source: Source; preview: Preview } | { kind: "done"; summary: Summary };

export function ImportDialog() {
  const open = useStore((s) => s.importing);
  return open ? <ImportFlow onClose={() => useStore.getState().setImporting(false)} /> : null;
}

function ImportFlow({ onClose }: { onClose: () => void }) {
  const [step, setStep] = useState<Step>({ kind: "choose" });
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="flex max-h-[calc(100%-2rem)] flex-col gap-[var(--space-md)] sm:max-w-[46rem]">
        {step.kind === "choose" && <Choose onPreview={(source, preview) => setStep({ kind: "preview", source, preview })} />}
        {step.kind === "preview" && <Review source={step.source} preview={step.preview} onBack={() => setStep({ kind: "choose" })} onDone={(summary) => setStep({ kind: "done", summary })} onCancel={onClose} />}
        {step.kind === "done" && <Done summary={step.summary} onClose={onClose} />}
      </DialogContent>
    </Dialog>
  );
}

/** A file from the native dialog; `undefined` when cancelled. No `extensions`: any file. */
async function pick(title: string, extensions?: string[]): Promise<string | null | undefined> {
  // The browser preview has no file system: its demo plan needs no file.
  if (!inTauri) return null;
  const p = await pickNative({ title, multiple: false, directory: false, filters: extensions && [{ name: title, extensions }] });
  return typeof p === "string" ? p : undefined;
}

function Choose({ onPreview }: { onPreview: (source: Source, p: Preview) => void }) {
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function go(id: string, source: Source, path: () => Promise<string | null | undefined>) {
    setError(null);
    try {
      const p = await path();
      if (p === undefined) return; // the file dialog was cancelled
      setBusy(id);
      onPreview(source, await importPreview(source, p));
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(null);
    }
  }

  const row = (id: string, label: string, run: () => void, primary = false) => (
    <Button key={id} variant={primary ? "secondary" : "ghost"} size="sm" onClick={run} disabled={busy !== null} aria-busy={busy === id}>
      {busy === id && <LoaderCircle className="animate-spin" aria-hidden />}
      {label}
    </Button>
  );

  const sources: { name: string; what: string; icon: React.ReactNode; actions: React.ReactNode[] }[] = [
    {
      name: "PuTTY",
      what: "Saved sessions, from a registry export (.reg)",
      icon: <Monitor aria-hidden />,
      actions: [
        ...(isWindows() ? [row("putty-reg", "From this computer's registry", () => void go("putty-reg", "putty-registry", async () => null), true)] : []),
        row("putty-file", "Choose a .reg file…", () => void go("putty-file", "putty-file", () => pick("PuTTY registry export", ["reg"])), !isWindows()),
      ],
    },
    {
      name: "OpenSSH",
      what: "Host entries from ssh config, with the files it includes",
      icon: <FileText aria-hidden />,
      actions: [
        row("ssh", "Read ~/.ssh/config", () => void go("ssh", "ssh-config", async () => null), true),
        row("ssh-file", "Another file…", () => void go("ssh-file", "ssh-config", () => pick("ssh config"))),
      ],
    },
    {
      name: "MobaXterm",
      what: "A sessions export (.mxtsessions) or MobaXterm.ini",
      icon: <AppWindow aria-hidden />,
      actions: [row("moba", "Choose a file…", () => void go("moba", "moba", () => pick("MobaXterm sessions", ["mxtsessions", "ini"])), true)],
    },
  ];

  return (
    <>
      <DialogHeader>
        <DialogTitle className="text-[length:var(--text-lg)]">Import Profiles</DialogTitle>
        <DialogDescription>Bring in the servers another tool already knows. You review everything first; nothing is saved until you confirm.</DialogDescription>
      </DialogHeader>
      <ul className="grid divide-y divide-border rounded-[var(--radius-md)] border border-border">
        {sources.map((s) => (
          <li key={s.name} className="flex flex-wrap items-center gap-x-[var(--space-md)] gap-y-[var(--space-xs)] px-[var(--space-md)] py-[var(--space-sm)]">
            <span className="text-muted-foreground [&_svg]:size-4">{s.icon}</span>
            <div className="min-w-0 flex-1">
              <h3 className="font-medium text-foreground">{s.name}</h3>
              <p className="text-muted-foreground">{s.what}</p>
            </div>
            <div className="flex flex-wrap gap-[var(--space-2xs)]">{s.actions}</div>
          </li>
        ))}
      </ul>
      <p className="text-[length:var(--text-xs)] text-muted-foreground">Passwords are never imported: PuTTY and ssh config hold none, and MobaXterm's are locked to the computer that saved them.</p>
      {error && (
        <p role="alert" className="flex gap-[var(--space-xs)] text-[var(--color-error)]">
          <TriangleAlert className="mt-0.5 size-4 shrink-0" aria-hidden />
          {error}
        </p>
      )}
    </>
  );
}

function Review({ source, preview, onBack, onDone, onCancel }: { source: Source; preview: Preview; onBack: () => void; onDone: (s: Summary) => void; onCancel: () => void }) {
  const { plan } = preview;
  const [selected, setSelected] = useState(() => initialSelection(plan));
  const [keepFile, setKeepFile] = useState<Set<string>>(() => new Set());
  const [phrases, setPhrases] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // Profiles that share a user, login methods and key get one shared Login (M6-08).
  const [share, setShare] = useState(false);
  const groups = useMemo(() => byFolder(plan), [plan]);
  const used = useMemo(() => new Set(keysInUse(plan, preview.keys, selected).map((k) => k.path)), [plan, preview.keys, selected]);
  const dupes = plan.profiles.filter((p) => p.duplicate).length;
  // The button that led here is gone: start keyboard users at the top of the review.
  const title = useRef<HTMLHeadingElement>(null);
  useEffect(() => title.current?.focus(), []);

  // Jump Hosts go with the entries that need them, both ways.
  const toggle = (items: number[], on: boolean) => setSelected((s) => (on ? withJumps(plan, new Set([...s, ...items])) : withoutJumps(plan, s, items)));

  async function submit() {
    setBusy(true);
    setError(null);
    try {
      const keys = preview.keys
        .filter((k) => used.has(k.path))
        .map((k) => ({ path: k.path, keepFile: !k.putty && keepFile.has(k.path), passphrase: k.encrypted && k.putty ? (phrases[k.path] ?? "") : null }));
      const before = new Set((useStore.getState().profiles ?? []).map((p) => p.id));
      const summary = await importApply(preview.token, [...selected].sort((a, b) => a - b), keys);
      await useStore.getState().refreshVault();
      if (share) {
        const st = useStore.getState();
        const added = (st.profiles ?? []).filter((p) => !before.has(p.id));
        const { logins, profiles } = groupLogins(added, st.logins ?? []);
        if (logins.length) await st.saveLogins([...(st.logins ?? []), ...logins]);
        const grouped = profiles.filter((p) => p.login_id);
        if (grouped.length) await st.saveProfiles(grouped);
      }
      onDone(summary);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      <DialogHeader>
        <DialogTitle ref={title} tabIndex={-1} className="text-[length:var(--text-lg)] outline-none">
          Import from {LABEL[source]}
        </DialogTitle>
        <DialogDescription>
          {plan.profiles.length - dupes} new · {dupes} already saved · {plan.skipped.length} skipped
          {plan.ignored > 0 && ` · ${plan.ignored} setting${plan.ignored === 1 ? "" : "s"} Terminax does not use`}
        </DialogDescription>
      </DialogHeader>

      <div className="-mx-[var(--space-md)] min-h-0 flex-1 overflow-y-auto border-t border-border px-[var(--space-md)] py-[var(--space-sm)]">
        {plan.notes.length > 0 && (
          <ul className="mb-[var(--space-sm)] grid gap-[var(--space-3xs)] text-[length:var(--text-xs)] text-muted-foreground">
            {plan.notes.map((n) => (
              <li key={n} className="flex gap-[var(--space-xs)]">
                <Info className="mt-px size-3.5 shrink-0" aria-hidden />
                {n}
              </li>
            ))}
          </ul>
        )}

        {plan.profiles.length === 0 && <p className="py-[var(--space-md)] text-muted-foreground">Nothing here can become a Profile; see what was skipped below.</p>}

        <div className="grid gap-[var(--space-md)]">
          {groups.map((g) => (
            <Folder key={g.folder} folder={g.folder} items={g.items} preview={preview} selected={selected} toggle={toggle} />
          ))}
        </div>

        {preview.keys.length > 0 && (
          <section aria-labelledby="import-keys" className="mt-[var(--space-lg)]">
            <h3 id="import-keys" className="mb-[var(--space-xs)] text-[length:var(--text-xs)] font-semibold tracking-[0.06em] text-muted-foreground uppercase">
              Keys
            </h3>
            <ul className="grid gap-[var(--space-xs)]">
              {preview.keys.map((k) => (
                <KeyRow key={k.path} k={k} used={used.has(k.path)} keep={keepFile.has(k.path)} setKeep={(on) => setKeepFile((s) => { const n = new Set(s); on ? n.add(k.path) : n.delete(k.path); return n; })} phrase={phrases[k.path] ?? ""} setPhrase={(v) => setPhrases((p) => ({ ...p, [k.path]: v }))} />
              ))}
            </ul>
          </section>
        )}

        {plan.skipped.length > 0 && (
          <details className="group mt-[var(--space-lg)]">
            <summary className="flex cursor-pointer list-none items-center gap-[var(--space-2xs)] rounded-[var(--radius-sm)] text-[length:var(--text-xs)] font-semibold tracking-[0.06em] text-muted-foreground uppercase focus-visible:outline-2 focus-visible:outline-[var(--color-focus)] [&::-webkit-details-marker]:hidden">
              <ChevronRight className="size-3.5 transition-transform duration-[var(--dur-micro)] group-open:rotate-90" aria-hidden />
              Skipped ({plan.skipped.length})
            </summary>
            <ul className="mt-[var(--space-xs)] grid gap-[var(--space-3xs)]">
              {plan.skipped.map((s, i) => (
                <li key={i} className="grid grid-cols-[minmax(0,14rem)_minmax(0,1fr)] gap-[var(--space-sm)]">
                  <span className="truncate font-mono text-[length:var(--text-xs)] text-foreground" title={s.name}>
                    {s.name}
                  </span>
                  <span className="text-muted-foreground">{s.reason}</span>
                </li>
              ))}
            </ul>
          </details>
        )}
      </div>

      {error && (
        <p role="alert" className="flex gap-[var(--space-xs)] text-[var(--color-error)]">
          <TriangleAlert className="mt-0.5 size-4 shrink-0" aria-hidden />
          {error}
        </p>
      )}
      <label className="flex items-start gap-[var(--space-xs)]">
        <input type="checkbox" className="mt-1 size-4 accent-[var(--color-accent)]" checked={share} onChange={(e) => setShare(e.target.checked)} />
        <span>
          Share one Login between SSH Profiles with the same user, login methods and key
          <span className="block text-muted-foreground">Then changing it in the Vault Tab changes all of them.</span>
        </span>
      </label>
      <DialogFooter className="items-center sm:justify-between">
        <Button variant="ghost" onClick={onBack} disabled={busy}>
          Back
        </Button>
        <div className="flex gap-[var(--space-xs)]">
          <Button variant="outline" onClick={onCancel} disabled={busy}>
            Cancel
          </Button>
          <Button onClick={() => void submit()} disabled={busy || selected.size === 0} aria-busy={busy}>
            {busy && <LoaderCircle className="animate-spin" aria-hidden />}
            Import {selected.size} Profile{selected.size === 1 ? "" : "s"}
          </Button>
        </div>
      </DialogFooter>
    </>
  );
}

function Folder({ folder, items, preview, selected, toggle }: { folder: string; items: number[]; preview: Preview; selected: Set<number>; toggle: (items: number[], on: boolean) => void }) {
  const all = useRef<HTMLInputElement>(null);
  const count = items.filter((i) => selected.has(i)).length;
  useEffect(() => void (all.current && (all.current.indeterminate = count > 0 && count < items.length)), [count, items.length]);
  const id = useId();
  const box = "size-3.5 shrink-0 accent-[var(--color-accent)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--color-focus)]";
  return (
    <fieldset aria-labelledby={id}>
      <label className="mb-[var(--space-2xs)] flex items-center gap-[var(--space-xs)]">
        <input ref={all} type="checkbox" className={box} checked={count === items.length} onChange={(e) => toggle(items, e.target.checked)} />
        <span id={id} className="font-semibold text-foreground">
          {folder || "No folder"}
        </span>
        <span className="text-[length:var(--text-xs)] text-muted-foreground tabular-nums">
          {count} of {items.length}
        </span>
      </label>
      <ul className="grid">
        {items.map((i) => {
          const p = preview.plan.profiles[i]!;
          const via = p.jump !== null ? preview.plan.profiles[p.jump]?.name : null;
          return (
            <li key={i} className="[content-visibility:auto] [contain-intrinsic-size:auto_2rem]">
              <label className="grid cursor-pointer grid-cols-[auto_minmax(0,1fr)] items-baseline gap-x-[var(--space-xs)] rounded-[var(--radius-sm)] py-[3px] pr-[var(--space-xs)] pl-[var(--space-md)] hover:bg-secondary/60">
                <input type="checkbox" className={`${box} translate-y-[2px]`} checked={selected.has(i)} onChange={(e) => toggle([i], e.target.checked)} />
                <span className="flex min-w-0 flex-wrap items-baseline gap-x-[var(--space-xs)]">
                  <span className="truncate text-foreground">{p.name}</span>
                  <span className="truncate font-mono text-[length:var(--text-xs)] text-muted-foreground">
                    {p.protocol !== "ssh" && `${protocolTag(p.protocol)}://`}
                    {address(p)}
                  </span>
                  {via && <span className="text-[length:var(--text-xs)] text-muted-foreground">via {via}</span>}
                  {p.duplicate && <span className="rounded-[var(--radius-pill)] border border-border px-[var(--space-xs)] text-[length:var(--text-xs)] text-muted-foreground">Already saved</span>}
                </span>
                {p.notes.length > 0 && (
                  <span className="col-start-2 text-[length:var(--text-xs)] text-[var(--color-ink-2)]">{p.notes.join(" · ")}</span>
                )}
              </label>
            </li>
          );
        })}
      </ul>
    </fieldset>
  );
}

function KeyRow({ k, used, keep, setKeep, phrase, setPhrase }: { k: KeyFile; used: boolean; keep: boolean; setKeep: (on: boolean) => void; phrase: string; setPhrase: (v: string) => void }) {
  const id = useId();
  const name = k.path.split(/[\\/]/).pop() ?? k.path;
  const missing = !k.found || k.problem;
  return (
    <li className={`grid gap-[var(--space-2xs)] rounded-[var(--radius-sm)] border border-border px-[var(--space-sm)] py-[var(--space-xs)] ${used || missing ? "" : "opacity-60"}`}>
      <div className="flex min-w-0 items-baseline gap-[var(--space-xs)]">
        <KeyRound className="size-3.5 shrink-0 translate-y-[2px] text-muted-foreground" aria-hidden />
        <span className="truncate font-mono text-[length:var(--text-xs)] text-foreground" title={k.path}>
          {k.path}
        </span>
      </div>
      {missing ? (
        <p className="flex gap-[var(--space-xs)] text-[length:var(--text-xs)] text-[var(--color-ink-2)]">
          <TriangleAlert className="size-3.5 shrink-0" aria-hidden />
          Not found{k.problem && k.found ? `: ${k.problem}` : ""}. Profiles that use it log in another way.
        </p>
      ) : !used ? (
        <p className="text-[length:var(--text-xs)] text-muted-foreground">No selected Profile uses it.</p>
      ) : k.putty ? (
        <div className="grid gap-[var(--space-2xs)]">
          <p className="text-[length:var(--text-xs)] text-muted-foreground">A PuTTY key: converted to OpenSSH and kept in the Vault.</p>
          {k.encrypted && (
            <label htmlFor={id} className="flex flex-wrap items-center gap-[var(--space-xs)] text-[length:var(--text-xs)]">
              <span className="text-foreground">Passphrase for {name}</span>
              <input
                id={id}
                type="password"
                value={phrase}
                onChange={(e) => setPhrase(e.target.value)}
                autoComplete="off"
                className="h-7 w-56 rounded-[var(--radius-sm)] border border-input bg-background px-2 text-foreground outline-none focus-visible:outline-2 focus-visible:outline-offset-[-1px] focus-visible:outline-[var(--color-focus)]"
              />
            </label>
          )}
        </div>
      ) : (
        <div role="radiogroup" aria-label={`How to use ${name}`} className="flex flex-wrap gap-x-[var(--space-md)] text-[length:var(--text-xs)]">
          {[
            [false, "Copy into the Vault"],
            [true, "Keep using the file"],
          ].map(([v, label]) => (
            <label key={String(v)} className="flex items-center gap-[var(--space-2xs)] text-foreground">
              <input type="radio" name={id} checked={keep === v} onChange={() => setKeep(v as boolean)} className="accent-[var(--color-accent)]" />
              {label}
            </label>
          ))}
          {k.encrypted && <span className="text-muted-foreground">Encrypted: its passphrase is asked for when you connect.</span>}
        </div>
      )}
    </li>
  );
}

function Done({ summary, onClose }: { summary: Summary; onClose: () => void }) {
  const show = (folder: string) => {
    useStore.getState().revealFolder(folder);
    onClose();
  };
  return (
    <>
      <DialogHeader>
        <DialogTitle className="flex items-center gap-[var(--space-xs)] text-[length:var(--text-lg)]">
          <Check className="size-5 text-[var(--color-success)]" aria-hidden />
          Imported
        </DialogTitle>
        <DialogDescription>
          {summary.created} Profile{summary.created === 1 ? "" : "s"} created, {summary.keys} key{summary.keys === 1 ? "" : "s"} added to the Vault, {summary.skipped} skipped.
        </DialogDescription>
      </DialogHeader>
      {summary.folders.length > 0 && (
        <div className="grid gap-[var(--space-xs)]">
          <p className="text-muted-foreground">New Profiles are in:</p>
          <ul className="flex flex-wrap gap-[var(--space-2xs)]">
            {summary.folders.map((f) => (
              <li key={f}>
                <Button variant="outline" size="sm" onClick={() => show(f)}>
                  {f}
                </Button>
              </li>
            ))}
          </ul>
        </div>
      )}
      <DialogFooter>
        <Button onClick={onClose} autoFocus>
          Done
        </Button>
      </DialogFooter>
    </>
  );
}
