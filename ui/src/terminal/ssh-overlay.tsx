import { useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from "react";
import { ShieldAlert, ShieldQuestion } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { knownHostTrust, profileSetPlainOk, profilesList, type SshState } from "@/lib/ipc";
import { PROTOCOLS, type Profile } from "@/profiles/model";
import { useStore } from "@/store";
import { remote } from "./host";

/** Whether the hop that answered is a Jump Host rather than the destination. */
const isJump = (s: { host: string; port: number }, p: Profile) => s.host !== p.host || s.port !== p.port;

const address = (p: Profile) => `${p.user ? `${p.user}@` : ""}${p.host}${p.port === (PROTOCOLS.find(([x]) => x === (p.protocol ?? "ssh"))?.[2] ?? 22) ? "" : `:${p.port}`}`;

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

function PromptForm({ paneId, s, active }: { paneId: string; s: Extract<SshState, { phase: "prompt" }>; active: boolean }) {
  const id = useId();
  const { prompt } = s;
  const [values, setValues] = useState(() => prompt.fields.map(() => ""));
  const [save, setSave] = useState(false);
  const ref = useRef<HTMLInputElement>(null);
  // Only the Pane being worked in takes focus: typing meant for another Pane must never land here.
  useEffect(() => {
    if (active) ref.current?.focus();
  }, [active]);
  // Passwords and passphrases are never empty; a server's own questions may accept an empty answer.
  const ready = !prompt.offerSave || values.every(Boolean);
  const answer = (a: { values: string[]; save: boolean } | null) => remote(paneId)?.answerPrompt(s.id, a);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (ready) answer({ values, save: prompt.offerSave && save });
  };
  const errId = `${id}-err`;
  return (
    <Card label={prompt.title}>
      <form onSubmit={submit} onKeyDown={(e) => e.key === "Escape" && answer(null)} className="grid gap-[var(--space-md)]">
        <div className="grid gap-[var(--space-2xs)]">
          <h2 className="font-semibold text-foreground">{prompt.title}</h2>
          {/* offerSave marks Terminax's own questions; everything else is text the server chose. */}
          {!prompt.offerSave && (
            <p className="text-muted-foreground">
              Asked by the server at <span className="font-mono">{prompt.hop}</span>
            </p>
          )}
          {prompt.instructions && <p className="whitespace-pre-wrap text-[var(--color-ink-2)]">{prompt.instructions}</p>}
        </div>
        {prompt.fields.map((f, i) => (
          <div key={i} className="grid gap-[var(--space-3xs)]">
            <label htmlFor={`${id}-${i}`} className="text-foreground">
              {f.label.trim().replace(/:$/, "")}
            </label>
            <Input
              ref={i === 0 ? ref : undefined}
              id={`${id}-${i}`}
              type={f.echo ? "text" : "password"}
              value={values[i]}
              onChange={(e) => setValues((v) => v.map((x, j) => (j === i ? e.target.value : x)))}
              autoComplete={f.echo ? "one-time-code" : "off"}
              spellCheck={false}
              aria-invalid={prompt.error ? true : undefined}
              aria-describedby={prompt.error ? errId : undefined}
              className="h-10 font-mono"
            />
          </div>
        ))}
        {prompt.error && (
          <p id={errId} role="alert" className="text-[var(--color-error)]">
            {prompt.error}
          </p>
        )}
        {prompt.offerSave && (
          <label className="flex items-center gap-[var(--space-xs)] text-[var(--color-ink-2)]">
            <input type="checkbox" checked={save} onChange={(e) => setSave(e.target.checked)} className="size-4 accent-[var(--color-accent)]" />
            Save in the Vault
          </label>
        )}
        <div className="flex gap-[var(--space-xs)]">
          <Button type="submit" disabled={!ready}>
            Continue
          </Button>
          <Button type="button" variant="outline" onClick={() => answer(null)}>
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
      await knownHostTrust(s.host, s.port, s.fingerprint);
      await remote(paneId)?.connectSsh();
    } catch (e) {
      setError(String(e));
    }
  };
  return (
    <Card label="Unknown host">
      <div className="flex items-start gap-[var(--space-sm)]">
        <ShieldQuestion className="mt-0.5 size-5 shrink-0 text-[var(--color-accent)]" aria-hidden />
        <div className="grid gap-[var(--space-2xs)]">
          <h2 className="font-semibold text-foreground">First connection to {s.host}</h2>
          {isJump(s, profile) && <p className="text-[var(--color-ink-2)]">It is a Jump Host on the way to {profile.host}.</p>}
          <p className="text-[var(--color-ink-2)]">
            Terminax has not seen this server{s.keyType === "TLS certificate" ? "'s TLS certificate" : ""} before. Compare the fingerprint with the one its administrator gives you, then trust it.
          </p>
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

function PlainWarning({ paneId, profile, active }: { paneId: string; profile: Profile; active: boolean }) {
  const [remember, setRemember] = useState(false);
  const connect = async () => {
    if (remember) {
      // Only the flag, and only if the Profile still matches what this warning showed.
      await profileSetPlainOk(profile)
        .then(async () => useStore.setState({ profiles: await profilesList() }))
        .catch(() => {});
    }
    remote(paneId)?.connectPlain();
  };
  return (
    <Card label="Not encrypted">
      <div className="flex items-start gap-[var(--space-sm)]">
        <ShieldAlert className="mt-0.5 size-5 shrink-0 text-[var(--color-accent)]" aria-hidden />
        <div className="grid gap-[var(--space-2xs)]">
          <h2 className="font-semibold text-foreground">{profile.protocol === "telnet" ? "Telnet" : "FTP"} is not encrypted</h2>
          <p className="text-[var(--color-ink-2)]">
            Anyone on the network path to <span className="font-mono text-foreground">{address(profile)}</span> can read everything in this Session, including the
            password you type. {profile.protocol === "telnet" ? "Use SSH when the device offers it." : "Use FTPS or SFTP when the server offers it."}
          </p>
        </div>
      </div>
      <label className="flex items-center gap-[var(--space-xs)] text-[var(--color-ink-2)]">
        <input type="checkbox" checked={remember} onChange={(e) => setRemember(e.target.checked)} className="size-4 accent-[var(--color-accent)]" />
        Don't ask again for this Profile
      </label>
      <div className="flex gap-[var(--space-xs)]">
        <Button onClick={() => void connect()}>Connect anyway</Button>
        {/* Focus rests on Cancel, so a stray Enter never connects in the clear. */}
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
        <h2 className="text-[length:var(--text-lg)] font-semibold text-foreground">
          The {s.keyType === "TLS certificate" ? "TLS certificate" : "host key"} of {s.host} has changed
        </h2>
        {isJump(s, profile) && <p className="text-[var(--color-ink-2)]">It is a Jump Host on the way to {profile.host}, so the whole connection is blocked.</p>}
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
            {state.phase === "authenticating" ? "Logging in to" : state.again ? "Reconnecting to" : "Connecting to"} <span className="font-mono text-foreground">{address(profile)}</span>…
          </p>
        </div>
      );
    case "prompt":
      return <PromptForm key={state.id} paneId={paneId} s={state} active={active} />;
    case "unknown-host":
      return <TrustPrompt paneId={paneId} profile={profile} s={state} active={active} />;
    case "changed-host":
      return <ChangedHost paneId={paneId} profile={profile} s={state} active={active} />;
    case "plain":
      return <PlainWarning paneId={paneId} profile={profile} active={active} />;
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
            <Button ref={retryRef} onClick={() => void remote(paneId)?.connectSsh()}>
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
