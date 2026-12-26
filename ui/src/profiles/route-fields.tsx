// The Profile dialog's Route field (ADR 0013) and its Forwards list (ADR 0017).

import { useId, type ReactNode } from "react";
import { Plus, Trash2, TriangleAlert } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { FORWARD_KINDS, forwardError, isFtp, MAX_FORWARDS, OWN_TOR, routeChoice, ROUTES, type FormErrors, type Forward, type ForwardKind, type Protocol, type Route, type RouteChoice } from "./model";

const err = "text-[var(--color-error)]";
const num = (s: string) => (/^\d+$/.test(s.trim()) ? Number(s.trim()) : NaN);

export function RouteField({ route, protocol, errors, onChange }: { route: Route | undefined; protocol: Protocol; errors: FormErrors; onChange: (r: Route) => void }) {
  const id = useId();
  const choice = routeChoice(route);
  const socks = route?.kind === "socks5" ? route : null;
  const pick = (c: RouteChoice) =>
    onChange(c === "direct" ? { kind: "direct" } : c === "tor" ? { kind: "tor" } : c === "own-tor" ? OWN_TOR : { kind: "socks5", host: "", port: 1080, user: "", ownTor: false });
  const hint = ROUTES.find(([c]) => c === choice)![2];
  return (
    <div className="grid gap-[var(--space-xs)]">
      <div className="grid content-start gap-[var(--space-3xs)]">
        <label htmlFor={`${id}-route`} className="text-foreground">
          Route
        </label>
        <Select value={choice} onValueChange={(v) => pick(v as RouteChoice)}>
          <SelectTrigger id={`${id}-route`} className="w-full" aria-describedby={errors.route ? `${id}-route-err` : `${id}-route-hint`} aria-invalid={errors.route ? true : undefined}>
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {ROUTES.map(([c, label]) => (
              <SelectItem key={c} value={c} disabled={c === "tor" && isFtp(protocol)}>
                {label}
                {c === "tor" && isFtp(protocol) ? " (not for FTP)" : ""}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        {errors.route ? (
          <p id={`${id}-route-err`} className={err}>
            {errors.route}
          </p>
        ) : (
          <p id={`${id}-route-hint`} className="text-muted-foreground">
            {hint}
          </p>
        )}
      </div>
      {socks && !socks.ownTor && (
        <div className="grid grid-cols-[1fr_6rem] gap-[var(--space-sm)] border-l-2 border-[var(--color-rule)] pl-[var(--space-sm)] sm:grid-cols-[1fr_6rem_1fr]">
          <Small id={`${id}-ph`} label="Proxy host" error={errors.proxyHost}>
            <Input id={`${id}-ph`} value={socks.host} onChange={(e) => onChange({ ...socks, host: e.target.value })} placeholder="proxy.lan" autoComplete="off" spellCheck={false} className="font-mono" aria-invalid={errors.proxyHost ? true : undefined} aria-describedby={errors.proxyHost ? `${id}-ph-err` : undefined} />
          </Small>
          <Small id={`${id}-pp`} label="Port" error={errors.proxyPort}>
            <Input id={`${id}-pp`} inputMode="numeric" value={Number.isNaN(socks.port) ? "" : String(socks.port)} onChange={(e) => onChange({ ...socks, port: num(e.target.value) })} className="font-mono" aria-invalid={errors.proxyPort ? true : undefined} aria-describedby={errors.proxyPort ? `${id}-pp-err` : undefined} />
          </Small>
          <Small wide id={`${id}-pu`} label="Proxy user (optional)" error={errors.proxyUser} hint="Its password is asked for when you connect.">
            <Input id={`${id}-pu`} value={socks.user} onChange={(e) => onChange({ ...socks, user: e.target.value })} autoComplete="off" spellCheck={false} className="font-mono" aria-invalid={errors.proxyUser ? true : undefined} aria-describedby={errors.proxyUser ? `${id}-pu-err` : `${id}-pu-hint`} />
          </Small>
        </div>
      )}
    </div>
  );
}

function Small({ id, label, error, hint, wide, children }: { id: string; label: string; error?: string; hint?: string; wide?: boolean; children: ReactNode }) {
  return (
    <div className={`grid content-start gap-[var(--space-3xs)] ${wide ? "col-span-2 sm:col-span-1" : ""}`}>
      <label htmlFor={id} className="text-[length:var(--text-sm)] text-foreground">
        {label}
      </label>
      {children}
      {error ? (
        <p id={`${id}-err`} className={err}>
          {error}
        </p>
      ) : (
        hint && (
          <p id={`${id}-hint`} className="text-[length:var(--text-xs)] text-muted-foreground">
            {hint}
          </p>
        )
      )}
    </div>
  );
}

export const blankForward = (): Forward => ({ kind: "local", listenPort: NaN, allInterfaces: false, targetHost: "localhost", targetPort: NaN });

/** One forward's inputs. Also used by the status-bar popover to add one for a Session. */
export function ForwardRow({ f, shown, onChange, onRemove, label }: { f: Forward; shown: boolean; onChange: (f: Forward) => void; onRemove?: () => void; label: string }) {
  const id = useId();
  const problem = shown ? forwardError(f) : null;
  const target = f.kind !== "dynamic";
  const field = "grid content-start gap-[var(--space-3xs)] text-[length:var(--text-sm)]";
  return (
    <fieldset aria-label={label} aria-describedby={problem ? `${id}-err` : undefined} className="grid gap-[var(--space-xs)] rounded-[var(--radius-sm)] border border-border p-[var(--space-sm)]">
      <div className="grid grid-cols-[minmax(8rem,1fr)_5.5rem] items-end gap-[var(--space-xs)] sm:grid-cols-[minmax(8rem,1fr)_5.5rem_minmax(6rem,1fr)_5.5rem_auto]">
        <div className={field}>
          <label htmlFor={`${id}-k`}>Kind</label>
          <Select value={f.kind} onValueChange={(v) => onChange({ ...f, kind: v as ForwardKind })}>
            <SelectTrigger id={`${id}-k`} className="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {FORWARD_KINDS.map(([k, l]) => (
                <SelectItem key={k} value={k}>
                  {l}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
        <div className={field}>
          <label htmlFor={`${id}-l`}>{f.kind === "remote" ? "Server port" : "Local port"}</label>
          <Input id={`${id}-l`} inputMode="numeric" value={Number.isNaN(f.listenPort) ? "" : String(f.listenPort)} onChange={(e) => onChange({ ...f, listenPort: num(e.target.value) })} className="font-mono" aria-invalid={problem?.includes("listening") ? true : undefined} />
        </div>
        {target && (
          <>
            <div className={field}>
              <label htmlFor={`${id}-h`}>{f.kind === "remote" ? "To host here" : "To host"}</label>
              <Input id={`${id}-h`} value={f.targetHost} onChange={(e) => onChange({ ...f, targetHost: e.target.value })} autoComplete="off" spellCheck={false} className="font-mono" aria-invalid={problem?.includes("host") ? true : undefined} />
            </div>
            <div className={field}>
              <label htmlFor={`${id}-p`}>Port</label>
              <Input id={`${id}-p`} inputMode="numeric" value={Number.isNaN(f.targetPort) || f.targetPort === 0 ? "" : String(f.targetPort)} onChange={(e) => onChange({ ...f, targetPort: num(e.target.value) })} className="font-mono" aria-invalid={problem?.includes("target port") ? true : undefined} />
            </div>
          </>
        )}
        {onRemove && (
          <Button type="button" variant="ghost" size="icon" onClick={onRemove} aria-label={`Remove ${label}`} className={target ? "" : "sm:col-start-5"}>
            <Trash2 aria-hidden />
          </Button>
        )}
      </div>
      <label className="flex items-center gap-[var(--space-xs)] text-[length:var(--text-sm)] text-[var(--color-ink-2)]">
        <input type="checkbox" checked={f.allInterfaces} onChange={(e) => onChange({ ...f, allInterfaces: e.target.checked })} className="size-4 accent-[var(--color-accent)]" />
        Listen on all interfaces
      </label>
      {f.allInterfaces && (
        <p className="flex items-start gap-[var(--space-2xs)] text-[length:var(--text-sm)] text-[var(--color-accent)]">
          <TriangleAlert className="mt-0.5 size-4 shrink-0" aria-hidden />
          {f.kind === "remote" ? "Anyone who can reach the server can use this port, if the server allows it." : "Anyone on your network can use this port, not only this computer."}
        </p>
      )}
      {problem && (
        <p id={`${id}-err`} className={`${err} text-[length:var(--text-sm)]`}>
          {problem}
        </p>
      )}
    </fieldset>
  );
}

export function ForwardsField({ forwards, error, shown, onChange }: { forwards: Forward[]; error?: string; shown: boolean; onChange: (f: Forward[]) => void }) {
  return (
    <div className="grid gap-[var(--space-xs)]">
      <div className="flex items-baseline justify-between gap-[var(--space-sm)]">
        <span className="text-foreground">Port forwards</span>
        <span className="text-[length:var(--text-xs)] text-muted-foreground">Started after each login</span>
      </div>
      {forwards.map((f, i) => (
        <ForwardRow key={i} f={f} shown={shown} label={`Forward ${i + 1}`} onChange={(n) => onChange(forwards.map((x, j) => (j === i ? n : x)))} onRemove={() => onChange(forwards.filter((_, j) => j !== i))} />
      ))}
      {error && !forwards.some(forwardError) && <p className={err}>{error}</p>}
      <Button type="button" variant="outline" size="sm" className="justify-self-start" disabled={forwards.length >= MAX_FORWARDS} onClick={() => onChange([...forwards, blankForward()])}>
        <Plus aria-hidden /> Add forward
      </Button>
    </div>
  );
}
