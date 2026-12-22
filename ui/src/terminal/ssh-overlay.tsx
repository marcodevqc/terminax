import { useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from "react";
import { ShieldAlert, ShieldQuestion } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { knownHostTrust, type SshState } from "@/lib/ipc";
import type { Profile } from "@/profiles/model";
import { useStore } from "@/store";
import { getHost } from "./host";

const address = (p: Profile) => `${p.user ? `${p.user}@` : ""}${p.host}${p.port === 22 ? "" : `:${p.port}`}`;

function Card({ children, label }: { children: ReactNode; label: string }) {
  return (
    <div className="absolute inset-0 z-[var(--z-raised)] grid place-items-center overflow-y-auto bg-background/85 p-[var(--space-md)]">
      <section aria-label={label} className="grid w-full max-w-[34rem] gap-[var(--space-md)] rounded-[var(--radius-card)] border border-border bg-card p-[var(--space-lg)] shadow-[var(--shadow-card)]">
        {children}
      </section>
    </div>
  );
}

function Fingerprint({ label, value }: { label: string; value: string }) {
  return (
    <div className="grid gap-[var(--space-3xs)]">
      <dt className="text-muted-foreground">{label}</dt>
      <dd className="m-0 font-mono text-[length:var(--text-sm)] break-all text-foreground select-all">{value}</dd>
    </div>
  );
}

function PasswordPrompt({ paneId, profile, error, active }: { paneId: string; profile: Profile; error?: string; active: boolean }) {
  const id = useId();
  const [pw, setPw] = useState("");
  const [save, setSave] = useState(false);
  const ref = useRef<HTMLInputElement>(null);
  // Only the Pane being worked in takes focus: typing meant for another Pane must never land here.
  useEffect(() => {
    if (active) ref.current?.focus();
  }, [error, active]);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (pw) void getHost(paneId)?.connectSsh(pw, save);
  };
  return (
    <Card label="Password">
      <form onSubmit={submit} className="grid gap-[var(--space-md)]">
        <div className="grid gap-[var(--space-3xs)]">
          <label htmlFor={id} className="text-foreground">
            Password for <span className="font-mono">{address(profile)}</span>
          </label>
          <Input
            ref={ref}
            id={id}
            type="password"
            value={pw}
            onChange={(e) => setPw(e.target.value)}
            autoComplete="off"
            spellCheck={false}
            aria-invalid={error ? true : undefined}
            aria-describedby={error ? `${id}-err` : undefined}
            onKeyDown={(e) => e.key === "Escape" && cancel(paneId)}
            className="h-10 font-mono"
          />
          {error && (
            <p id={`${id}-err`} role="alert" className="text-[var(--color-error)]">
              {error}
            </p>
          )}
        </div>
        <label className="flex items-center gap-[var(--space-xs)] text-[var(--color-ink-2)]">
          <input type="checkbox" checked={save} onChange={(e) => setSave(e.target.checked)} className="size-4 accent-[var(--color-accent)]" />
          Save in the Vault
        </label>
        <div className="flex gap-[var(--space-xs)]">
          <Button type="submit" disabled={!pw}>
            Connect
          </Button>
          <Button type="button" variant="outline" onClick={() => cancel(paneId)}>
            Cancel
          </Button>
        </div>
      </form>
    </Card>
  );
}

const cancel = (paneId: string) => useStore.getState().setPaneInfo(paneId, { ssh: { phase: "failed", reason: "Not connected." } });

function TrustPrompt({ paneId, profile, s, active }: { paneId: string; profile: Profile; s: Extract<SshState, { phase: "unknown-host" }>; active: boolean }) {
  const [error, setError] = useState<string | null>(null);
  const trust = async () => {
    try {
      await knownHostTrust(profile.host, profile.port, s.fingerprint);
      await getHost(paneId)?.connectSsh();
    } catch (e) {
      setError(String(e));
    }
  };
  return (
    <Card label="Unknown host">
      <div className="flex items-start gap-[var(--space-sm)]">
        <ShieldQuestion className="mt-0.5 size-5 shrink-0 text-[var(--color-accent)]" aria-hidden />
        <div className="grid gap-[var(--space-2xs)]">
          <h2 className="font-semibold text-foreground">First connection to {profile.host}</h2>
          <p className="text-[var(--color-ink-2)]">Terminax has not seen this server before. Compare the fingerprint with the one its administrator gives you, then trust it.</p>
        </div>
      </div>
      <dl className="m-0 grid gap-[var(--space-sm)] rounded-[var(--radius-sm)] bg-background p-[var(--space-sm)]">
        <Fingerprint label="Key type" value={s.keyType} />
        <Fingerprint label="SHA-256 fingerprint" value={s.fingerprint} />
      </dl>
      {error && (
        <p role="alert" className="text-[var(--color-error)]">
          {error}
        </p>
      )}
      <div className="flex gap-[var(--space-xs)]">
        {/* Focus rests on Cancel, so a stray Enter or Space never trusts a key. */}
        <Button onClick={() => void trust()}>Trust and connect</Button>
        <Button variant="outline" autoFocus={active} onClick={() => cancel(paneId)}>
          Cancel
        </Button>
      </div>
    </Card>
  );
}

function ChangedHost({ paneId, profile, s, active }: { paneId: string; profile: Profile; s: Extract<SshState, { phase: "changed-host" }>; active: boolean }) {
  return (
    <div role="alert" className="absolute inset-0 z-[var(--z-raised)] overflow-y-auto bg-background p-[var(--space-xl)]">
      <div className="grid max-w-[44rem] gap-[var(--space-md)]">
        <ShieldAlert className="size-7 text-[var(--color-error)]" aria-hidden />
        <h2 className="text-[length:var(--text-lg)] font-semibold text-foreground">The host key of {profile.host} has changed</h2>
        <p className="text-[var(--color-ink-2)]">
          The server answered with a different key than the one you trusted. Either it was reinstalled or its key was replaced, or someone between you and it is
          pretending to be it. Terminax did not send your password and will not connect.
        </p>
        <dl className="m-0 grid gap-[var(--space-sm)] border-l-2 border-[var(--color-error)] pl-[var(--space-md)]">
          <Fingerprint label={`Presented now (${s.keyType})`} value={s.fingerprint} />
          <Fingerprint label="Trusted before" value={s.knownFingerprint} />
        </dl>
        <p className="text-[var(--color-ink-2)]">Ask the server's administrator whether the key changed, and check the new fingerprint with them.</p>
        <div>
          <Button variant="outline" autoFocus={active} onClick={() => useStore.getState().closePane(paneId)}>
            Close pane
          </Button>
        </div>
      </div>
    </div>
  );
}

export function SshOverlay({ paneId, profile, state, active }: { paneId: string; profile: Profile; state: SshState; active: boolean }) {
  const retryRef = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (active && state.phase === "failed") retryRef.current?.focus();
  }, [state, active]);

  switch (state.phase) {
    case "connecting":
    case "authenticating":
      return (
        <div className="absolute inset-0 z-[var(--z-raised)] grid place-items-center bg-background/85" role="status" aria-live="polite">
          <p className="flex items-center gap-[var(--space-xs)] text-[var(--color-ink-2)]">
            <span aria-hidden className="size-2 animate-pulse rounded-full bg-[var(--color-accent)]" />
            {state.phase === "connecting" ? "Connecting to" : "Logging in to"} <span className="font-mono text-foreground">{address(profile)}</span>…
          </p>
        </div>
      );
    case "password":
      return <PasswordPrompt key={state.error ?? ""} paneId={paneId} profile={profile} error={state.error} active={active} />;
    case "unknown-host":
      return <TrustPrompt paneId={paneId} profile={profile} s={state} active={active} />;
    case "changed-host":
      return <ChangedHost paneId={paneId} profile={profile} s={state} active={active} />;
    case "failed":
      return (
        <Card label="Not connected">
          <div className="grid gap-[var(--space-2xs)]">
            <h2 className="font-semibold text-foreground">Could not connect to {address(profile)}</h2>
            <p role="alert" className="text-[var(--color-ink-2)]">
              {state.reason}
            </p>
          </div>
          <div className="flex gap-[var(--space-xs)]">
            <Button ref={retryRef} onClick={() => void getHost(paneId)?.connectSsh()}>
              Retry
            </Button>
            <Button variant="outline" onClick={() => useStore.getState().closePane(paneId)}>
              Close pane
            </Button>
          </div>
        </Card>
      );
  }
}
