// Highlight rules and triggers in the Vault Tab (M6-04): the lists, the editor, and the question
// asked the first time a "send text" trigger would type into a Profile's Pane.

import { useId, useState, type FormEvent } from "react";
import { Bell, BellRing, Keyboard, Pencil, Plus } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { useStore } from "@/store";
import { check, type Action, type Highlight, type Rules, type Trigger } from "./model";
import { answer, useRules } from "./store";

type Editing = { kind: "highlight"; value: Highlight } | { kind: "trigger"; value: Trigger };

const newHighlight = (): Highlight => ({ id: crypto.randomUUID(), pattern: "", regex: false, ignoreCase: true, color: "#ffb547", style: "text", profiles: [], enabled: true });
const newTrigger = (): Trigger => ({ id: crypto.randomUUID(), name: "", pattern: "", regex: false, ignoreCase: false, action: { kind: "notify" }, profiles: [], allowed: [], enabled: true });

const ACTIONS: Record<Action["kind"], string> = { notify: "Notify me", bell: "Ring the bell", send: "Type text" };
const actionIcon = { notify: BellRing, bell: Bell, send: Keyboard };

export function RulesPanel() {
  const rules = useRules((s) => s.rules);
  const error = useRules((s) => s.error);
  const slow = useRules((s) => s.slow);
  const profiles = useStore((s) => s.profiles) ?? [];
  const [editing, setEditing] = useState<Editing | null>(null);
  if (!rules) return null;
  const scope = (ids: string[]) => (ids.length ? ids.map((id) => profiles.find((p) => p.id === id)?.name ?? "a deleted Profile").join(", ") : "every Pane");
  const toggle = (next: Rules) => void useRules.getState().save(next);
  const flags = (r: { regex: boolean; ignoreCase: boolean }) => [r.regex ? "regex" : "plain text", r.ignoreCase ? "any case" : null].filter(Boolean).join(" · ");
  const tooSlow = (id: string) =>
    slow.includes(id) && (
      <span role="status" className="text-[var(--color-error)]">
        Off until restart: it took too long on a line
      </span>
    );

  return (
    <section aria-labelledby="rules-heading" className="grid gap-[var(--space-md)] border-t border-border pt-[var(--space-lg)]">
      <div className="grid gap-[var(--space-3xs)]">
        <h2 id="rules-heading" className="text-[length:var(--text-lg)] font-semibold text-foreground">
          Highlights and triggers
        </h2>
        <p className="max-w-[60ch] text-muted-foreground">Patterns matched on what a Pane prints. A highlight colours the match; a trigger notifies you, rings the bell, or types text. The built-in highlights are switched on in Settings.</p>
      </div>
      {error && (
        <p role="alert" className="text-[var(--color-error)]">
          {error}
        </p>
      )}

      <div className="grid gap-[var(--space-xs)]">
        <div className="flex items-center justify-between gap-[var(--space-sm)]">
          <h3 className="font-semibold text-foreground">Highlights</h3>
          <Button size="sm" variant="outline" onClick={() => setEditing({ kind: "highlight", value: newHighlight() })}>
            <Plus aria-hidden /> New highlight
          </Button>
        </div>
        {!rules.highlights.length && <p className="text-muted-foreground">None yet.</p>}
        <ul className="m-0 grid list-none p-0">
          {rules.highlights.map((h) => (
            <li key={h.id} className="grid grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-[var(--space-sm)] border-b border-border py-[var(--space-xs)]">
              <Switch checked={h.enabled} aria-label={`Use the highlight ${h.pattern}`} onCheckedChange={(v) => toggle({ ...rules, highlights: rules.highlights.map((x) => (x.id === h.id ? { ...x, enabled: v } : x)) })} />
              <div className="grid min-w-0 gap-[var(--space-3xs)]">
                <code className="truncate font-mono" style={h.style === "background" ? { background: h.color, color: "var(--color-paper)" } : { color: h.color }}>
                  {h.pattern}
                </code>
                <span className="text-muted-foreground">
                  {flags(h)} · {h.style === "background" ? "marked" : "coloured"} · in {scope(h.profiles)}
                </span>
                {tooSlow(h.id)}
              </div>
              <Button size="icon" variant="ghost" onClick={() => setEditing({ kind: "highlight", value: h })} aria-label={`Edit the highlight ${h.pattern}`}>
                <Pencil aria-hidden />
              </Button>
            </li>
          ))}
        </ul>
      </div>

      <div className="grid gap-[var(--space-xs)]">
        <div className="flex items-center justify-between gap-[var(--space-sm)]">
          <h3 className="font-semibold text-foreground">Triggers</h3>
          <Button size="sm" variant="outline" onClick={() => setEditing({ kind: "trigger", value: newTrigger() })}>
            <Plus aria-hidden /> New trigger
          </Button>
        </div>
        {!rules.triggers.length && <p className="text-muted-foreground">None yet.</p>}
        <ul className="m-0 grid list-none p-0">
          {rules.triggers.map((t) => {
            const Icon = actionIcon[t.action.kind];
            return (
              <li key={t.id} className="grid grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-[var(--space-sm)] border-b border-border py-[var(--space-xs)]">
                <Switch checked={t.enabled} aria-label={`Use the trigger ${t.name}`} onCheckedChange={(v) => toggle({ ...rules, triggers: rules.triggers.map((x) => (x.id === t.id ? { ...x, enabled: v } : x)) })} />
                <div className="grid min-w-0 gap-[var(--space-3xs)]">
                  <span className="flex items-center gap-[var(--space-xs)] font-semibold text-foreground">
                    <Icon className="size-3.5 text-[var(--color-accent)]" aria-hidden />
                    {t.name}
                  </span>
                  <code className="truncate font-mono text-[length:var(--text-sm)] text-[var(--color-ink-2)]">{t.pattern}</code>
                  <span className="text-muted-foreground">
                    {ACTIONS[t.action.kind]}
                    {t.action.kind === "send" ? `: ${t.action.text.split("\n")[0]}` : ""} · {flags(t)} · in {scope(t.profiles)}
                  </span>
                  {tooSlow(t.id)}
                </div>
                <Button size="icon" variant="ghost" onClick={() => setEditing({ kind: "trigger", value: t })} aria-label={`Edit the trigger ${t.name}`}>
                  <Pencil aria-hidden />
                </Button>
              </li>
            );
          })}
        </ul>
      </div>

      {editing && <RuleEditor editing={editing} rules={rules} close={() => setEditing(null)} />}
    </section>
  );
}

function RuleEditor({ editing, rules, close }: { editing: Editing; rules: Rules; close: () => void }) {
  const id = useId();
  const profiles = useStore((s) => s.profiles) ?? [];
  const [v, setV] = useState(editing.value);
  const [error, setError] = useState<string | null>(null);
  const isTrigger = editing.kind === "trigger";
  const t = v as Trigger;
  const h = v as Highlight;
  const list = isTrigger ? rules.triggers : rules.highlights;
  const exists = list.some((x) => x.id === v.id);
  const bad = v.pattern ? check(v) : null;
  const set = (patch: Partial<Highlight & Trigger>) => (setV({ ...v, ...patch } as typeof v), setError(null));

  const write = async (next: (Highlight | Trigger)[]) => {
    const all = isTrigger ? { ...rules, triggers: next as Trigger[] } : { ...rules, highlights: next as Highlight[] };
    if (await useRules.getState().save(all)) close();
    else setError(useRules.getState().error);
  };
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (isTrigger && !t.name.trim()) return setError("Give the trigger a name.");
    const why = check(v);
    if (why) return setError(`The pattern does not work: ${why}`);
    if (isTrigger && t.action.kind === "send" && !t.action.text) return setError("Write the text to type.");
    // A yes was given to this pattern and this text: change either and it is asked again.
    const old = rules.triggers.find((x) => x.id === v.id);
    const same = old && old.pattern === t.pattern && old.regex === t.regex && old.ignoreCase === t.ignoreCase && JSON.stringify(old.action) === JSON.stringify(t.action);
    const clean = isTrigger ? { ...t, name: t.name.trim(), allowed: same ? t.allowed : [] } : v;
    void write(exists ? list.map((x) => (x.id === v.id ? clean : x)) : [...list, clean]);
  };

  return (
    <Dialog open onOpenChange={(o) => !o && close()}>
      <DialogContent className="sm:max-w-[34rem]">
        <DialogHeader>
          <DialogTitle className="text-[length:var(--text-lg)]">{`${exists ? "Edit" : "New"} ${isTrigger ? "trigger" : "highlight"}`}</DialogTitle>
          <DialogDescription>Kept in your Vault. Patterns are matched a line at a time; one that takes too long is turned off, never left to freeze a Pane.</DialogDescription>
        </DialogHeader>
        <form onSubmit={submit} noValidate className="grid gap-[var(--space-md)]">
          {isTrigger && (
            <div className="grid gap-[var(--space-3xs)]">
              <label htmlFor={`${id}-name`} className="text-foreground">
                Name
              </label>
              <Input id={`${id}-name`} autoFocus value={t.name} onChange={(e) => set({ name: e.target.value })} className="h-10" maxLength={200} />
            </div>
          )}
          <div className="grid gap-[var(--space-3xs)]">
            <label htmlFor={`${id}-pattern`} className="text-foreground">
              Pattern
            </label>
            <Input
              id={`${id}-pattern`}
              autoFocus={!isTrigger}
              value={v.pattern}
              onChange={(e) => set({ pattern: e.target.value })}
              spellCheck={false}
              autoComplete="off"
              maxLength={1024}
              className="h-10 font-mono"
              aria-invalid={bad ? true : undefined}
              aria-describedby={bad ? `${id}-bad` : undefined}
            />
            {bad && (
              <p id={`${id}-bad`} className="text-[var(--color-error)]">
                {bad}
              </p>
            )}
            <div className="flex flex-wrap gap-x-[var(--space-lg)] gap-y-[var(--space-2xs)]">
              <label className="flex items-center gap-[var(--space-xs)]">
                <input type="checkbox" checked={v.regex} onChange={(e) => set({ regex: e.target.checked })} className="size-4 accent-[var(--color-accent)]" />
                Regular expression
              </label>
              <label className="flex items-center gap-[var(--space-xs)]">
                <input type="checkbox" checked={v.ignoreCase} onChange={(e) => set({ ignoreCase: e.target.checked })} className="size-4 accent-[var(--color-accent)]" />
                Any case
              </label>
            </div>
          </div>

          {!isTrigger ? (
            <fieldset className="flex flex-wrap items-center gap-x-[var(--space-lg)] gap-y-[var(--space-2xs)]">
              <legend className="mb-[var(--space-3xs)] text-foreground">Look</legend>
              <label className="flex items-center gap-[var(--space-xs)]">
                <input type="color" value={h.color} onChange={(e) => set({ color: e.target.value })} className="h-8 w-10 cursor-pointer rounded-[var(--radius-sm)] border border-border bg-transparent" />
                Colour
              </label>
              <label className="flex items-center gap-[var(--space-xs)]">
                <input type="radio" name={`${id}-style`} checked={h.style === "text"} onChange={() => set({ style: "text" })} className="accent-[var(--color-accent)]" />
                Colour the text
              </label>
              <label className="flex items-center gap-[var(--space-xs)]">
                <input type="radio" name={`${id}-style`} checked={h.style === "background"} onChange={() => set({ style: "background" })} className="accent-[var(--color-accent)]" />
                Mark behind it
              </label>
            </fieldset>
          ) : (
            <fieldset className="grid gap-[var(--space-2xs)]">
              <legend className="mb-[var(--space-3xs)] text-foreground">When it matches</legend>
              {(Object.keys(ACTIONS) as Action["kind"][]).map((k) => (
                <label key={k} className="flex items-center gap-[var(--space-xs)]">
                  <input type="radio" name={`${id}-action`} checked={t.action.kind === k} onChange={() => set({ action: k === "send" ? { kind: "send", text: "", enter: false } : { kind: k } })} className="accent-[var(--color-accent)]" />
                  {ACTIONS[k]}
                  <span className="text-muted-foreground">{k === "notify" ? "(only when Terminax is in the background; the line is shown)" : k === "send" ? "(never in a Burner Session; asked once per Profile)" : ""}</span>
                </label>
              ))}
              {t.action.kind === "send" && (
                <div className="grid gap-[var(--space-3xs)] pl-[var(--space-lg)]">
                  <label htmlFor={`${id}-text`} className="text-foreground">
                    Text to type
                  </label>
                  <Input id={`${id}-text`} value={t.action.text} onChange={(e) => set({ action: { ...(t.action as Extract<Action, { kind: "send" }>), text: e.target.value } })} spellCheck={false} maxLength={4096} className="h-10 font-mono" />
                  <label className="flex items-center gap-[var(--space-xs)]">
                    <input type="checkbox" checked={t.action.enter} onChange={(e) => set({ action: { ...(t.action as Extract<Action, { kind: "send" }>), enter: e.target.checked } })} className="size-4 accent-[var(--color-accent)]" />
                    Press Enter after it
                  </label>
                </div>
              )}
            </fieldset>
          )}

          <fieldset className="grid gap-[var(--space-2xs)]">
            <legend className="mb-[var(--space-3xs)] text-foreground">Used in</legend>
            <label className="flex items-center gap-[var(--space-xs)]">
              <input type="checkbox" checked={v.profiles.length === 0} onChange={(e) => e.target.checked && set({ profiles: [] })} className="size-4 accent-[var(--color-accent)]" />
              Every Pane
            </label>
            {profiles.length > 0 && (
              <div className="grid max-h-32 gap-[var(--space-3xs)] overflow-y-auto rounded-[var(--radius-sm)] border border-border p-[var(--space-xs)]">
                {profiles.map((p) => (
                  <label key={p.id} className="flex items-center gap-[var(--space-xs)]">
                    <input type="checkbox" checked={v.profiles.includes(p.id)} onChange={(e) => set({ profiles: e.target.checked ? [...v.profiles, p.id] : v.profiles.filter((x) => x !== p.id) })} className="size-4 accent-[var(--color-accent)]" />
                    {p.name || p.host}
                  </label>
                ))}
              </div>
            )}
          </fieldset>

          {error && (
            <p role="alert" className="text-[var(--color-error)]">
              {error}
            </p>
          )}
          <DialogFooter className="sm:justify-between">
            {exists ? (
              <Button type="button" variant="ghost" onClick={() => void write(list.filter((x) => x.id !== v.id))}>
                Delete
              </Button>
            ) : (
              <span />
            )}
            <div className="flex gap-[var(--space-xs)]">
              <Button type="button" variant="outline" onClick={close}>
                Cancel
              </Button>
              <Button type="submit">Save</Button>
            </div>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

/** Asked the first time a "send text" trigger would type into a Profile's Pane. */
export function TriggerAsk() {
  const asking = useRules((s) => s.asking);
  const where = useStore((s) => (asking ? (s.paneProfiles[asking.paneId]?.name ?? "the local shell") : ""));
  if (!asking || asking.trigger.action.kind !== "send") return null;
  return (
    <Dialog open onOpenChange={(o) => !o && void answer(false)}>
      <DialogContent className="sm:max-w-[32rem]">
        <DialogHeader>
          <DialogTitle className="text-[length:var(--text-lg)]">Let “{asking.trigger.name}” type into {where}?</DialogTitle>
          <DialogDescription>The Pane printed a line that matches it. Yes is remembered for this Profile; no lasts until Terminax restarts.</DialogDescription>
        </DialogHeader>
        <dl className="grid gap-[var(--space-2xs)]">
          <dt className="text-muted-foreground">The line</dt>
          <dd className="m-0 truncate rounded-[var(--radius-sm)] bg-secondary p-[var(--space-xs)] font-mono">{asking.line}</dd>
          <dt className="text-muted-foreground">It would type</dt>
          <dd className="m-0 rounded-[var(--radius-sm)] bg-secondary p-[var(--space-xs)] font-mono whitespace-pre-wrap break-all">
            {asking.trigger.action.text}
            {asking.trigger.action.enter ? " ⏎" : ""}
          </dd>
        </dl>
        <DialogFooter>
          <Button variant="outline" autoFocus onClick={() => void answer(false)}>
            No
          </Button>
          <Button onClick={() => void answer(true)}>Yes, for this Profile</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
