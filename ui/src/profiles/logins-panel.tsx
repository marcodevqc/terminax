// Shared Logins in the Vault Tab (M6-08): a user, login methods and key that several SSH
// Profiles use. Saving one changes every Profile that uses it.

import { useEffect, useId, useState, type FormEvent } from "react";
import { Pencil, Plus } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { keysList, type KeyEntry } from "@/lib/ipc";
import { useStore } from "@/store";
import { LoginMethods } from "./login-methods";
import { LOGINS, newId, type SharedLogin } from "./model";

const blankLogin = (): SharedLogin => ({ id: newId(), name: "", user: "", logins: ["key", "password"], key: null });

/** Why a Login cannot be saved, or null. The backend checks the same. */
export function loginError(l: SharedLogin): string | null {
  if (!l.name.trim()) return "Give it a name.";
  if (!l.user.trim() || /\s/.test(l.user) || l.user.startsWith("-")) return "A user name without spaces is required.";
  if (!l.logins.length) return "Choose at least one login method.";
  return null;
}

export function LoginsPanel() {
  const logins = useStore((s) => s.logins);
  const profiles = useStore((s) => s.profiles) ?? [];
  const [editing, setEditing] = useState<SharedLogin | null>(null);
  if (!logins) return null;
  const users = (id: string) => profiles.filter((p) => p.login_id === id);
  return (
    <section aria-labelledby="logins-heading" className="grid gap-[var(--space-md)] border-t border-border pt-[var(--space-lg)]">
      <div className="flex flex-wrap items-end justify-between gap-[var(--space-sm)]">
        <div className="grid gap-[var(--space-3xs)]">
          <h2 id="logins-heading" className="text-[length:var(--text-lg)] font-semibold text-foreground">
            Logins
          </h2>
          <p className="max-w-[60ch] text-muted-foreground">One user, login methods and key for many SSH Profiles. Change it here and every Profile using it follows.</p>
        </div>
        <Button size="sm" onClick={() => setEditing(blankLogin())}>
          <Plus aria-hidden /> New Login
        </Button>
      </div>
      {!logins.length && <p className="text-muted-foreground">No Logins yet. Pick one in a Profile, or for many at once: select Profiles in the sidebar with Ctrl+click.</p>}
      <ul className="m-0 grid list-none p-0">
        {logins.map((l) => {
          const n = users(l.id).length;
          return (
            <li key={l.id} className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-[var(--space-sm)] border-b border-border py-[var(--space-xs)]">
              <div className="grid min-w-0 gap-[var(--space-3xs)]">
                <span className="font-semibold text-foreground">{l.name}</span>
                <span className="truncate text-muted-foreground">
                  <span className="font-mono text-[var(--color-ink-2)]">{l.user}</span> · {l.logins.map((x) => LOGINS.find(([k]) => k === x)?.[1].toLowerCase()).join(", then ")} · used by {n} {n === 1 ? "Profile" : "Profiles"}
                </span>
              </div>
              <Button size="icon" variant="ghost" onClick={() => setEditing(l)} aria-label={`Edit ${l.name}`}>
                <Pencil aria-hidden />
              </Button>
            </li>
          );
        })}
      </ul>
      {editing && <LoginEditor login={editing} isNew={!logins.some((l) => l.id === editing.id)} using={users(editing.id).length} onClose={() => setEditing(null)} />}
    </section>
  );
}

function LoginEditor({ login, isNew, using, onClose }: { login: SharedLogin; isNew: boolean; using: number; onClose: () => void }) {
  const [l, setL] = useState(login);
  const [error, setError] = useState<string | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [keys, setKeys] = useState<KeyEntry[]>([]);
  const id = useId();
  useEffect(() => void keysList().then(setKeys, () => {}), []);
  const all = useStore((s) => s.logins) ?? [];

  const save = async (next: SharedLogin[]) => {
    try {
      await useStore.getState().saveLogins(next);
      onClose();
    } catch (e) {
      setError(String(e));
    }
  };
  const submit = (e: FormEvent) => {
    e.preventDefault();
    const bad = loginError(l);
    if (bad) return setError(bad);
    const clean = { ...l, name: l.name.trim(), user: l.user.trim(), key: l.logins.includes("key") ? l.key : null };
    void save(isNew ? [...all, clean] : all.map((x) => (x.id === l.id ? clean : x)));
  };

  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="sm:max-w-[30rem]">
        <DialogHeader>
          <DialogTitle className="text-[length:var(--text-lg)]">{isNew ? "New Login" : `Edit ${login.name}`}</DialogTitle>
          {!isNew && using > 0 && <DialogDescription>Used by {using === 1 ? "one Profile" : `${using} Profiles`}: they all change when you save. A new user forgets their saved passwords.</DialogDescription>}
        </DialogHeader>
        {confirmDelete ? (
          <div className="grid gap-[var(--space-md)]">
            <p>
              {using ? `${using === 1 ? "One Profile uses" : `${using} Profiles use`} this Login. They keep its user, login methods and key as their own.` : "No Profile uses this Login."}
            </p>
            <DialogFooter>
              <Button variant="outline" autoFocus onClick={() => setConfirmDelete(false)}>
                Keep it
              </Button>
              <Button variant="destructive" onClick={() => void save(all.filter((x) => x.id !== login.id))}>
                Delete Login
              </Button>
            </DialogFooter>
          </div>
        ) : (
          <form onSubmit={submit} noValidate className="grid gap-[var(--space-sm)]">
            <div className="grid gap-[var(--space-3xs)]">
              <label htmlFor={`${id}-name`} className="text-foreground">
                Name
              </label>
              <Input id={`${id}-name`} autoFocus value={l.name} onChange={(e) => setL({ ...l, name: e.target.value })} placeholder="Ops on-call" autoComplete="off" />
            </div>
            <div className="grid grid-cols-2 gap-[var(--space-sm)]">
              <div className="grid gap-[var(--space-3xs)]">
                <label htmlFor={`${id}-user`} className="text-foreground">
                  User
                </label>
                <Input id={`${id}-user`} className="font-mono" value={l.user} onChange={(e) => setL({ ...l, user: e.target.value })} spellCheck={false} autoComplete="off" />
              </div>
              <div className="grid gap-[var(--space-3xs)]">
                <label htmlFor={`${id}-key`} className="text-foreground">
                  Key
                </label>
                <Select value={l.key ?? "__none"} onValueChange={(v) => setL({ ...l, key: v === "__none" ? null : v })}>
                  <SelectTrigger id={`${id}-key`} className="w-full">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="__none">None</SelectItem>
                    {keys.map((k) => (
                      <SelectItem key={k.id} value={k.id}>
                        {k.name}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>
            </div>
            <fieldset className="grid gap-[var(--space-3xs)]">
              <legend className="mb-[var(--space-3xs)] text-foreground">Log in with</legend>
              <LoginMethods value={l.logins} onChange={(logins) => setL({ ...l, logins })} />
            </fieldset>
            {error && (
              <p role="alert" className="text-[var(--color-error)]">
                {error}
              </p>
            )}
            <DialogFooter className="sm:justify-between">
              {!isNew ? (
                <Button type="button" variant="ghost" onClick={() => setConfirmDelete(true)}>
                  Delete…
                </Button>
              ) : (
                <span />
              )}
              <div className="flex gap-[var(--space-xs)]">
                <Button type="button" variant="outline" onClick={onClose}>
                  Cancel
                </Button>
                <Button type="submit">Save</Button>
              </div>
            </DialogFooter>
          </form>
        )}
      </DialogContent>
    </Dialog>
  );
}
