import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { LockKeyhole, LockKeyholeOpen } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { vaultCreate, vaultUnlock } from "@/lib/ipc";
import { useStore } from "@/store";
import { KeysPanel } from "./keys-panel";
import { LoginsPanel } from "@/profiles/logins-panel";
import { SnippetsPanel } from "@/snippets/snippets-panel";
import { RulesPanel } from "@/highlights/rules-panel";
import { strength } from "./strength";

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

function PasswordField({
  label,
  value,
  onChange,
  error,
  autoFocus,
  autoComplete,
  describedBy,
}: {
  label: string;
  value: string;
  onChange: (v: string) => void;
  error?: string | null;
  autoFocus?: boolean;
  autoComplete: string;
  describedBy?: string;
}) {
  const id = useId();
  const ref = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (autoFocus) ref.current?.focus();
  }, [autoFocus]);
  return (
    <div className="grid gap-[var(--space-3xs)]">
      <label htmlFor={id} className="text-foreground">
        {label}
      </label>
      <Input
        ref={ref}
        id={id}
        type="password"
        value={value}
        onChange={(e) => onChange(e.target.value)}
        autoComplete={autoComplete}
        spellCheck={false}
        aria-invalid={error ? true : undefined}
        aria-describedby={[error ? `${id}-err` : null, describedBy].filter(Boolean).join(" ") || undefined}
        className="h-10 font-mono text-[length:var(--text-base)]"
      />
      {error && (
        <p id={`${id}-err`} role="alert" className="text-[var(--color-error)]">
          {error}
        </p>
      )}
    </div>
  );
}

function Meter({ password, id }: { password: string; id: string }) {
  const s = strength(password);
  const tone = s.score === 1 ? "bg-[var(--color-error)]" : s.score === 2 ? "bg-[var(--color-accent)]" : "bg-foreground";
  return (
    <div id={id} className="grid grid-cols-[minmax(0,1fr)_4rem] items-center gap-[var(--space-sm)]" aria-live="polite">
      <div className="grid grid-cols-3 gap-[var(--space-3xs)]" aria-hidden>
        {[1, 2, 3].map((n) => (
          <span key={n} className={`h-1 rounded-full ${s.score >= n ? tone : "bg-[var(--color-rule)]"}`} />
        ))}
      </div>
      <span className="text-right text-muted-foreground">{s.label && `${s.label}`}</span>
    </div>
  );
}

function CreateForm() {
  const [pw, setPw] = useState("");
  const [confirm, setConfirm] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [mismatch, setMismatch] = useState(false);
  const meterId = useId();

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if ([...pw].length < 8) return setError("Use at least 8 characters.");
    if (pw !== confirm) return setMismatch(true);
    setBusy(true);
    setError(null);
    try {
      await vaultCreate(pw);
      await useStore.getState().refreshVault();
    } catch (err) {
      setError(message(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <form onSubmit={submit} className="grid gap-[var(--space-md)]" aria-busy={busy}>
      <PasswordField
        label="Master password"
        value={pw}
        onChange={(v) => (setPw(v), setError(null))}
        error={error}
        autoFocus
        autoComplete="new-password"
        describedBy={meterId}
      />
      <Meter password={pw} id={meterId} />
      <PasswordField
        label="Type it again"
        value={confirm}
        onChange={(v) => (setConfirm(v), setMismatch(false))}
        error={mismatch ? "The two passwords differ." : null}
        autoComplete="new-password"
      />
      <p className="max-w-[38ch] text-[var(--color-ink-2)]">
        If you forget this password, nothing can recover the Vault. Not us, not a reset email: there is none.
      </p>
      <div>
        <Button type="submit" size="lg" disabled={busy}>
          {busy ? "Creating…" : "Create Vault"}
        </Button>
      </div>
    </form>
  );
}

/** `compact` fits the sidebar: no autofocus, a full-width button. */
export function UnlockForm({ compact = false }: { compact?: boolean }) {
  const [pw, setPw] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!pw) return;
    setBusy(true);
    setError(null);
    try {
      await vaultUnlock(pw);
      setPw("");
      await useStore.getState().refreshVault();
    } catch (err) {
      setError(message(err).replace(/^./, (c) => c.toUpperCase()) + ".");
    } finally {
      setBusy(false);
    }
  };

  return (
    <form onSubmit={submit} className="grid gap-[var(--space-md)]" aria-busy={busy}>
      <PasswordField label="Master password" value={pw} onChange={(v) => (setPw(v), setError(null))} error={error} autoFocus={!compact} autoComplete="current-password" />
      <div>
        <Button type="submit" size="lg" disabled={busy || !pw} className={compact ? "w-full" : undefined}>
          {busy ? "Unlocking…" : "Unlock"}
        </Button>
      </div>
    </form>
  );
}

function Unlocked() {
  const lock = useStore((s) => s.lockVault);
  const ref = useRef<HTMLButtonElement>(null);
  useEffect(() => ref.current?.focus(), []);
  return (
    <div className="grid gap-[var(--space-md)]">
      <p className="max-w-[44ch] text-[var(--color-ink-2)]">
        Open for this session. It locks again after the idle time set in Settings, when the computer sleeps, or when you press Ctrl+Shift+L.
      </p>
      <div className="flex flex-wrap gap-[var(--space-xs)]">
        <Button ref={ref} size="lg" onClick={() => void lock()}>
          Lock now
        </Button>
        <Button size="lg" variant="outline" onClick={() => useStore.getState().openSettings()}>
          Vault settings
        </Button>
      </div>
    </div>
  );
}

const CONTENTS: [string, string][] = [
  ["Profiles", "hosts, users, ports and login methods"],
  ["Known Hosts", "the server keys you have trusted"],
  ["Passwords and keys", "only the ones you choose to save"],
  ["History", "the hosts you connected to, most recent first"],
  ["Snippets and rules", "your saved commands, highlights, triggers, and the Tabs to restore"],
];

export function VaultView() {
  const vault = useStore((s) => s.vault);
  if (!vault) return <div className="h-full" aria-busy="true" />;
  const mode = vault.unlocked ? "open" : vault.exists ? "locked" : "new";
  const Icon = mode === "open" ? LockKeyholeOpen : LockKeyhole;
  const title = mode === "new" ? "Create your Vault" : mode === "locked" ? "Unlock your Vault" : "Vault unlocked";

  return (
    <div className="h-full overflow-y-auto">
      <div className="mx-auto grid max-w-[64rem] gap-[var(--space-2xl)] px-[var(--space-lg)] py-[var(--space-2xl)] md:grid-cols-[minmax(0,26rem)_minmax(0,1fr)]">
        <div className="grid content-start gap-[var(--space-lg)]">
          <div className="grid gap-[var(--space-xs)]">
            <Icon className={`size-6 ${mode === "open" ? "text-[var(--color-accent)]" : "text-[var(--color-ink-2)]"}`} aria-hidden />
            <h1 className="text-[length:var(--text-display)] font-semibold tracking-[var(--tracking-display)] text-foreground">{title}</h1>
            {mode === "new" && <p className="text-[var(--color-ink-2)]">One password protects everything Terminax remembers about your servers.</p>}
            {mode === "locked" && <p className="text-[var(--color-ink-2)]">Local shells work without it. Profiles and SSH need it.</p>}
          </div>
          {mode === "new" ? <CreateForm /> : mode === "locked" ? <UnlockForm /> : <Unlocked />}
        </div>

        <aside aria-label="About the Vault" className="grid content-start gap-[var(--space-lg)] border-t border-border pt-[var(--space-lg)] md:border-t-0 md:border-l md:pt-0 md:pl-[var(--space-xl)]">
          <div className="grid gap-[var(--space-xs)]">
            <h2 className="font-semibold text-foreground">What it holds</h2>
            <dl className="grid gap-[var(--space-xs)]">
              {CONTENTS.map(([k, v]) => (
                <div key={k} className="grid grid-cols-[10rem_minmax(0,1fr)] gap-[var(--space-sm)] border-b border-border pb-[var(--space-xs)]">
                  <dt className="text-foreground">{k}</dt>
                  <dd className="text-muted-foreground">{v}</dd>
                </div>
              ))}
            </dl>
          </div>
          <div className="grid gap-[var(--space-xs)]">
            <h2 className="font-semibold text-foreground">How it is sealed</h2>
            <p className="max-w-[48ch] text-muted-foreground">
              Your password goes through <span className="font-mono text-[var(--color-ink-2)]">Argon2id</span> (128 MiB, 4 passes), which unwraps a random
              key; that key seals the file with <span className="font-mono text-[var(--color-ink-2)]">XChaCha20-Poly1305</span>. One file,{" "}
              <span className="font-mono text-[var(--color-ink-2)]">vault.bin</span>, readable only by your user. Nothing leaves this computer.
            </p>
          </div>
        </aside>
        {mode === "open" && (
          <div className="md:col-span-2">
            <KeysPanel />
            <LoginsPanel />
          </div>
        )}
        {mode === "open" && (
          <div className="md:col-span-2">
            <SnippetsPanel />
            <RulesPanel />
          </div>
        )}
      </div>
    </div>
  );
}
