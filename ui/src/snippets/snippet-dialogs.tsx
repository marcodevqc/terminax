// The Snippet dialogs (M6-02): the variables form shown before a Snippet with variables is
// typed, and the editor.

import { useId, useState, type FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { useStore } from "@/store";
import { asks, MAX_BODY, paneFilled, type Context, type Snippet } from "./model";
import { useSnippets } from "./store";

function RunForm({ snippet, ctx }: { snippet: Snippet; ctx: Context }) {
  const id = useId();
  const vars = asks(snippet.body, ctx);
  const [values, setValues] = useState<Record<string, string>>(() => Object.fromEntries(vars.map((v) => [v.name, v.default ?? ""])));
  const [missing, setMissing] = useState<string | null>(null);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    // A variable with no default must be answered, and a Pane value always; another one with a
    // default may be emptied on purpose.
    const empty = vars.find((v) => (v.default === null || paneFilled(v.name)) && !values[v.name]);
    if (empty) return setMissing(empty.name);
    useSnippets.getState().finish(values);
  };
  return (
    <form onSubmit={submit} noValidate className="grid gap-[var(--space-md)]">
      {vars.map((v, i) => (
        <div key={v.name} className="grid gap-[var(--space-3xs)]">
          <label htmlFor={`${id}-${i}`} className="font-mono text-foreground">
            {v.name}
          </label>
          <Input
            id={`${id}-${i}`}
            autoFocus={i === 0}
            value={values[v.name] ?? ""}
            onChange={(e) => (setValues({ ...values, [v.name]: e.target.value }), setMissing(null))}
            spellCheck={false}
            autoComplete="off"
            // A recorded password prompt, or anything named like one: not shown as typed.
            type={/pass(word|phrase)|secret|token/i.test(v.name) ? "password" : "text"}
            className="h-10 font-mono"
            aria-invalid={missing === v.name ? true : undefined}
            aria-describedby={missing === v.name ? `${id}-err` : undefined}
          />
        </div>
      ))}
      {missing && (
        <p id={`${id}-err`} role="alert" className="text-[var(--color-error)]">
          {missing} needs a value.
        </p>
      )}
      <DialogFooter>
        <Button type="button" variant="outline" onClick={() => useSnippets.getState().finish(null)}>
          Cancel
        </Button>
        <Button type="submit">{snippet.run ? "Run" : "Type it"}</Button>
      </DialogFooter>
    </form>
  );
}

export function SnippetRun() {
  const running = useSnippets((s) => s.running);
  if (!running) return null;
  return (
    <Dialog open onOpenChange={(o) => !o && useSnippets.getState().finish(null)}>
      <DialogContent className="sm:max-w-[30rem]">
        <DialogHeader>
          <DialogTitle className="text-[length:var(--text-lg)]">{running.snippet.name}</DialogTitle>
          <DialogDescription>
            {asks(running.snippet.body, running.ctx).some((v) => paneFilled(v.name) && v.default !== null)
              ? "Fill in the values. One came from the Pane with characters a shell could run: check it before it is typed."
              : "Fill in the values."}
          </DialogDescription>
        </DialogHeader>
        <RunForm snippet={running.snippet} ctx={running.ctx} />
      </DialogContent>
    </Dialog>
  );
}

function EditForm({ start }: { start: Snippet }) {
  const id = useId();
  const all = useSnippets((s) => s.list) ?? [];
  const profiles = useStore((s) => s.profiles) ?? [];
  const [s, setS] = useState(start);
  const [tags, setTags] = useState(start.tags.join(", "));
  const [error, setError] = useState<string | null>(null);
  const exists = all.some((x) => x.id === start.id);
  const close = () => useSnippets.getState().edit(null);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!s.name.trim()) return setError("Give it a name.");
    if (!s.body) return setError("Write the text it types.");
    if (new Blob([s.body]).size > MAX_BODY) return setError("The text is longer than 64 KiB.");
    const next = { ...s, name: s.name.trim(), tags: tags.split(",").map((t) => t.trim()).filter(Boolean) };
    const list = exists ? all.map((x) => (x.id === s.id ? next : x)) : [...all, next];
    if (await useSnippets.getState().save(list)) close();
    else setError(useSnippets.getState().error);
  };
  const remove = async () => {
    if (await useSnippets.getState().save(all.filter((x) => x.id !== s.id))) close();
  };
  const scope = (pid: string, on: boolean) => setS({ ...s, profiles: on ? [...s.profiles, pid] : s.profiles.filter((p) => p !== pid) });

  return (
    <form onSubmit={(e) => void submit(e)} noValidate className="grid gap-[var(--space-md)]">
      <div className="grid gap-[var(--space-3xs)]">
        <label htmlFor={`${id}-name`} className="text-foreground">
          Name
        </label>
        <Input id={`${id}-name`} autoFocus value={s.name} onChange={(e) => setS({ ...s, name: e.target.value })} className="h-10" maxLength={200} />
      </div>
      <div className="grid gap-[var(--space-3xs)]">
        <label htmlFor={`${id}-body`} className="text-foreground">
          Text
        </label>
        <Textarea
          id={`${id}-body`}
          value={s.body}
          onChange={(e) => setS({ ...s, body: e.target.value })}
          spellCheck={false}
          rows={5}
          className="font-mono"
          aria-describedby={`${id}-body-hint`}
        />
        <p id={`${id}-body-hint`} className="text-muted-foreground">
          <span className="font-mono">{"{{name}}"}</span> asks when it runs, <span className="font-mono">{"{{name:default}}"}</span> pre-fills it; <span className="font-mono">{"{{profile.host}}"}</span>, <span className="font-mono">{"{{profile.user}}"}</span> and <span className="font-mono">{"{{cwd}}"}</span> come from the Pane. A line <span className="font-mono">{"{{wait:text}}"}</span> makes it a Macro: each line is typed with Enter, and it waits up to 15 s for that text first.
        </p>
      </div>
      <div className="grid gap-[var(--space-3xs)]">
        <label htmlFor={`${id}-tags`} className="text-foreground">
          Tags
        </label>
        <Input id={`${id}-tags`} value={tags} onChange={(e) => setTags(e.target.value)} className="h-10" aria-describedby={`${id}-tags-hint`} />
        <p id={`${id}-tags-hint`} className="text-muted-foreground">
          Separated by commas.
        </p>
      </div>
      <fieldset className="grid gap-[var(--space-2xs)]">
        <legend className="mb-[var(--space-3xs)] text-foreground">Offered in</legend>
        <label className="flex items-center gap-[var(--space-xs)]">
          <input type="checkbox" checked={s.profiles.length === 0} onChange={(e) => e.target.checked && setS({ ...s, profiles: [] })} className="size-4 accent-[var(--color-accent)]" />
          Every Pane
        </label>
        {profiles.length > 0 && (
          <div className="grid max-h-32 gap-[var(--space-3xs)] overflow-y-auto rounded-[var(--radius-sm)] border border-border p-[var(--space-xs)]">
            {profiles.map((p) => (
              <label key={p.id} className="flex items-center gap-[var(--space-xs)]">
                <input type="checkbox" checked={s.profiles.includes(p.id)} onChange={(e) => scope(p.id, e.target.checked)} className="size-4 accent-[var(--color-accent)]" />
                {p.name || p.host}
              </label>
            ))}
          </div>
        )}
      </fieldset>
      <div className="flex flex-wrap gap-x-[var(--space-lg)] gap-y-[var(--space-xs)]">
        <label className="flex items-center gap-[var(--space-xs)]">
          <input type="checkbox" checked={s.run} onChange={(e) => setS({ ...s, run: e.target.checked })} className="size-4 accent-[var(--color-accent)]" />
          Press Enter after typing it
        </label>
        <label className="flex items-center gap-[var(--space-xs)]">
          <input type="checkbox" checked={s.pinned} onChange={(e) => setS({ ...s, pinned: e.target.checked })} className="size-4 accent-[var(--color-accent)]" />
          Show on the button bar
        </label>
      </div>
      {error && (
        <p role="alert" className="text-[var(--color-error)]">
          {error}
        </p>
      )}
      <DialogFooter className="sm:justify-between">
        {exists ? (
          <Button type="button" variant="ghost" onClick={() => void remove()}>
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
  );
}

export function SnippetEditor() {
  const editing = useSnippets((s) => s.editing);
  const known = useSnippets((s) => s.list?.some((x) => x.id === editing?.id));
  if (!editing) return null;
  return (
    <Dialog open onOpenChange={(o) => !o && useSnippets.getState().edit(null)}>
      <DialogContent className="sm:max-w-[36rem]">
        <DialogHeader>
          <DialogTitle className="text-[length:var(--text-lg)]">{known ? "Edit Snippet" : "New Snippet"}</DialogTitle>
          <DialogDescription>Kept in your Vault. It types into the Pane; nothing runs unless you ask for Enter.</DialogDescription>
        </DialogHeader>
        <EditForm key={editing.id} start={editing} />
      </DialogContent>
    </Dialog>
  );
}
