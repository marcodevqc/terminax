import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { Copy, FileKey2, KeyRound, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { writeClipboard } from "@/lib/clipboard";
import { keyAddFile, keyDelete, keyGenerate, keyImport, keysList, type KeyEntry } from "@/lib/ipc";

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

function KeyRow({ k, onDeleted }: { k: KeyEntry; onDeleted: () => void }) {
  const [copied, setCopied] = useState(false);
  const [confirm, setConfirm] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const copy = async () => {
    try {
      await writeClipboard(k.public);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch (e) {
      setError(message(e));
    }
  };
  const remove = async () => {
    try {
      await keyDelete(k.id);
      onDeleted();
    } catch (e) {
      setError(message(e));
    }
  };
  return (
    <li className="grid gap-[var(--space-2xs)] border-b border-border py-[var(--space-sm)]">
      <div className="flex flex-wrap items-baseline gap-x-[var(--space-sm)] gap-y-[var(--space-3xs)]">
        <span className="font-semibold text-foreground">{k.name}</span>
        <span className="font-mono text-muted-foreground">{k.kind}</span>
        {k.encrypted && <span className="text-muted-foreground">passphrase-protected</span>}
      </div>
      <p className="m-0 font-mono text-[length:var(--text-sm)] break-all text-[var(--color-ink-2)] select-all">{k.fingerprint}</p>
      <p className="m-0 text-muted-foreground">{k.path ? <>Read from <span className="font-mono break-all">{k.path}</span> each time</> : "Kept in the Vault"}</p>
      <div className="flex flex-wrap items-center gap-[var(--space-xs)]">
        <Button size="sm" variant="outline" onClick={() => void copy()}>
          <Copy aria-hidden /> {copied ? "Copied" : "Copy public key"}
        </Button>
        {confirm ? (
          <>
            <span className="text-foreground">Delete {k.name}? Profiles using it will need another key.</span>
            <Button size="sm" variant="destructive" onClick={() => void remove()}>
              Delete
            </Button>
            <Button size="sm" variant="outline" autoFocus onClick={() => setConfirm(false)}>
              Keep
            </Button>
          </>
        ) : (
          <Button size="sm" variant="ghost" onClick={() => setConfirm(true)} aria-label={`Delete ${k.name}`}>
            <Trash2 aria-hidden /> Delete
          </Button>
        )}
        <span aria-live="polite" className="sr-only">
          {copied ? "Public key copied" : ""}
        </span>
      </div>
      {error && (
        <p role="alert" className="m-0 text-[var(--color-error)]">
          {error}
        </p>
      )}
    </li>
  );
}

type Mode = "generate" | "import" | "file";

function AddKey({ onAdded }: { onAdded: () => void }) {
  const id = useId();
  const [mode, setMode] = useState<Mode>("generate");
  const [name, setName] = useState("");
  const [path, setPath] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const fileRef = useRef<HTMLInputElement>(null);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!name.trim()) return setError("Give the key a name.");
    setBusy(true);
    setError(null);
    try {
      if (mode === "generate") await keyGenerate(name);
      else if (mode === "file") await keyAddFile(name, path.trim());
      else {
        const file = fileRef.current?.files?.[0];
        if (!file) throw new Error("Choose the private key file.");
        await keyImport(name, await file.text());
      }
      setName("");
      setPath("");
      if (fileRef.current) fileRef.current.value = "";
      onAdded();
    } catch (err) {
      setError(message(err));
    } finally {
      setBusy(false);
    }
  };

  const MODES: [Mode, string][] = [
    ["generate", "Generate Ed25519"],
    ["import", "Import a file"],
    ["file", "Use a file on disk"],
  ];
  return (
    <form onSubmit={submit} className="grid gap-[var(--space-sm)]" aria-busy={busy}>
      <div role="radiogroup" aria-label="How to add the key" className="flex flex-wrap gap-x-[var(--space-md)] gap-y-[var(--space-2xs)]">
        {MODES.map(([m, label]) => (
          <label key={m} className="flex items-center gap-[var(--space-3xs)] text-[var(--color-ink-2)]">
            <input type="radio" name={`${id}-mode`} checked={mode === m} onChange={() => (setMode(m), setError(null))} className="accent-[var(--color-accent)]" />
            {label}
          </label>
        ))}
      </div>
      <div className="grid gap-[var(--space-3xs)]">
        <label htmlFor={`${id}-name`} className="text-foreground">
          Name
        </label>
        <Input id={`${id}-name`} value={name} onChange={(e) => setName(e.target.value)} placeholder="laptop-2026" autoComplete="off" spellCheck={false} />
      </div>
      {mode === "import" && (
        <div className="grid gap-[var(--space-3xs)]">
          <label htmlFor={`${id}-file`} className="text-foreground">
            Private key file
          </label>
          <input ref={fileRef} id={`${id}-file`} type="file" className="text-[var(--color-ink-2)]" />
          <p className="m-0 text-muted-foreground">OpenSSH format, with or without a passphrase. Its contents are sealed in the Vault.</p>
        </div>
      )}
      {mode === "file" && (
        <div className="grid gap-[var(--space-3xs)]">
          <label htmlFor={`${id}-path`} className="text-foreground">
            Full path
          </label>
          <Input id={`${id}-path`} value={path} onChange={(e) => setPath(e.target.value)} placeholder="/home/you/.ssh/id_ed25519" autoComplete="off" spellCheck={false} className="font-mono" />
          <p className="m-0 text-muted-foreground">Only the path is saved; the file is read when you connect.</p>
        </div>
      )}
      {error && (
        <p role="alert" className="m-0 text-[var(--color-error)]">
          {error}
        </p>
      )}
      <div>
        <Button type="submit" disabled={busy}>
          {mode === "generate" ? <KeyRound aria-hidden /> : <FileKey2 aria-hidden />}
          {busy ? "Adding…" : "Add key"}
        </Button>
      </div>
    </form>
  );
}

export function KeysPanel() {
  const [keys, setKeys] = useState<KeyEntry[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const refresh = () => keysList().then(setKeys, (e) => setError(message(e)));
  useEffect(() => void refresh(), []);
  return (
    <section aria-labelledby="keys-heading" className="grid gap-[var(--space-md)] border-t border-border pt-[var(--space-lg)]">
      <div className="grid gap-[var(--space-3xs)]">
        <h2 id="keys-heading" className="text-[length:var(--text-lg)] font-semibold text-foreground">
          SSH keys
        </h2>
        <p className="max-w-[60ch] text-muted-foreground">Choose one in a Profile to log in with it. Passphrases are asked for when you connect, and saved only if you say so.</p>
      </div>
      <div className="grid gap-[var(--space-xl)] md:grid-cols-[minmax(0,1fr)_minmax(0,22rem)]">
        <div>
          {error && (
            <p role="alert" className="text-[var(--color-error)]">
              {error}
            </p>
          )}
          {keys && !keys.length && <p className="text-muted-foreground">No keys yet.</p>}
          <ul className="m-0 grid list-none p-0">
            {keys?.map((k) => (
              <KeyRow key={k.id} k={k} onDeleted={() => void refresh()} />
            ))}
          </ul>
        </div>
        <AddKey onAdded={() => void refresh()} />
      </div>
    </section>
  );
}
