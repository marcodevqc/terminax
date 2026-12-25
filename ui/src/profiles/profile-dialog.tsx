import { useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import type { FollowShell } from "@/files/model";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { keysList, type KeyEntry } from "@/lib/ipc";
import { pickDownloadFolder } from "@/files/ipc";
import { LOG_NOTE } from "@/terminal/log-dialog";
import { useStore } from "@/store";
import { ForwardsField, RouteField } from "./route-fields";
import { LoginMethods } from "./login-methods";
import { SerialFields } from "./serial-fields";
import { defaultDesktop, defaultSerial, allFolders, fromForm, isDesktop, isFtp, jumpCandidates, PROTOCOLS, validate, withProtocol, type FormErrors, type Profile, type ProfileForm, type Protocol } from "./model";

export const SWATCHES = ["#e06c75", "#d19a66", "#e5c07b", "#98c379", "#56b6c2", "#61afef", "#c678dd", "#abb2bf"];

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

function Field({ id, label, error, hint, children }: { id: string; label: string; error?: string; hint?: string; children: ReactNode }) {
  return (
    <div className="grid content-start gap-[var(--space-3xs)]">
      <label htmlFor={id} className="text-foreground">
        {label}
      </label>
      {children}
      {error ? (
        <p id={`${id}-err`} className="text-[var(--color-error)]">
          {error}
        </p>
      ) : (
        hint && (
          <p id={`${id}-hint`} className="text-muted-foreground">
            {hint}
          </p>
        )
      )}
    </div>
  );
}

const described = (id: string, error?: string, hint = false) => ({
  "aria-invalid": error ? true : undefined,
  "aria-describedby": error ? `${id}-err` : hint ? `${id}-hint` : undefined,
});

export function ProfileDialog({ initial, mode, onClose }: { initial: ProfileForm; mode: "new" | "edit"; onClose: () => void }) {
  const id = useId();
  const profiles = useStore((s) => s.profiles) ?? [];
  const [f, setF] = useState(initial);
  const [errors, setErrors] = useState<FormErrors>({});
  const [tried, setTried] = useState(false);
  const [busy, setBusy] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  const formRef = useRef<HTMLFormElement>(null);
  const [keys, setKeys] = useState<KeyEntry[]>([]);
  useEffect(() => {
    keysList().then(setKeys, () => setKeys([]));
  }, []);

  const set = <K extends keyof ProfileForm>(k: K, v: ProfileForm[K]) => update({ ...f, [k]: v });
  const update = (next: ProfileForm) => {
    setF(next);
    setSaveError(null);
    // Errors appear on the first save, then follow each edit.
    if (tried) setErrors(validate(next));
  };

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setTried(true);
    const errs = validate(f);
    setErrors(errs);
    if (Object.keys(errs).length) {
      requestAnimationFrame(() => formRef.current?.querySelector<HTMLElement>("[aria-invalid=true]")?.focus());
      return;
    }
    setBusy(true);
    try {
      await useStore.getState().saveProfile(fromForm(f));
      onClose();
    } catch (err) {
      setSaveError(message(err));
    } finally {
      setBusy(false);
    }
  };

  const jumps = jumpCandidates(profiles, f.id);
  const ids = { name: `${id}-name`, host: `${id}-host`, port: `${id}-port`, user: `${id}-user`, key: `${id}-key`, logins: `${id}-logins`, jump: `${id}-jump`, folder: `${id}-folder`, tags: `${id}-tags`, follow: `${id}-follow`, protocol: `${id}-protocol`, stats: `${id}-stats`, shared: `${id}-shared`, log: `${id}-log`, logFolder: `${id}-logfolder`, x11: `${id}-x11`, domain: `${id}-domain`, nla: `${id}-nla`, clipboard: `${id}-clipboard`, viewOnly: `${id}-viewonly` };
  const desktop = isDesktop(f.protocol);
  const d = f.desktop ?? defaultDesktop();
  const setD = (patch: Partial<typeof d>) => set("desktop", { ...d, ...patch });
  const ssh = f.protocol === "ssh";
  const serverStats = useStore((s) => s.config.terminal.server_stats);
  const logins = useStore((s) => s.logins) ?? [];
  const shared = f.login_id ? logins.find((l) => l.id === f.login_id) : undefined;
  const plain = f.protocol === "telnet" || f.protocol === "ftp" || f.protocol === "vnc";

  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="max-h-[calc(100%-2rem)] overflow-y-auto sm:max-w-[34rem]" onOpenAutoFocus={(e) => (e.preventDefault(), document.getElementById(ids.host)?.focus())}>
        <DialogHeader>
          <DialogTitle className="text-[length:var(--text-lg)]">{mode === "new" ? "New Profile" : `Edit ${initial.name || initial.host}`}</DialogTitle>
          <DialogDescription>Saved in your Vault. Passwords and keys are asked for when you connect.</DialogDescription>
        </DialogHeader>

        <form ref={formRef} onSubmit={submit} noValidate className="grid gap-[var(--space-md)]" aria-busy={busy}>
          <Field id={ids.protocol} label="Protocol" hint={plain ? "Not encrypted: anyone on the network path can read everything, including the password." : undefined}>
            <Select value={f.protocol} onValueChange={(v) => update(withProtocol(f, v as Protocol))}>
              <SelectTrigger id={ids.protocol} className="w-full" aria-describedby={plain ? `${ids.protocol}-hint` : undefined}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {PROTOCOLS.map(([value, label]) => (
                  <SelectItem key={value} value={value}>
                    {label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </Field>

          {f.protocol === "serial" ? (
            <SerialFields spec={f.serial ?? defaultSerial()} error={errors.serial} onChange={(serial) => update({ ...f, serial, host: serial.port })} />
          ) : (
          <div className="grid grid-cols-[minmax(0,1fr)_6rem] gap-[var(--space-sm)]">
            <Field id={ids.host} label="Host" error={errors.host}>
              <Input id={ids.host} value={f.host} onChange={(e) => set("host", e.target.value)} placeholder="server.example.com" spellCheck={false} autoComplete="off" required className="font-mono" {...described(ids.host, errors.host)} />
            </Field>
            <Field id={ids.port} label="Port" error={errors.port}>
              <Input id={ids.port} value={f.port} onChange={(e) => set("port", e.target.value)} inputMode="numeric" autoComplete="off" className="font-mono tabular-nums" {...described(ids.port, errors.port)} />
            </Field>
          </div>
          )}

          {ssh && !!logins.length && (
            <Field id={ids.shared} label="Login" hint={shared ? `User, login methods and key come from the Login “${shared.name}”. Change them there, in the Vault Tab, for every Profile that uses it.` : "A Login shares one user, login methods and key between Profiles."}>
              <Select
                value={shared?.id ?? "__own"}
                onValueChange={(v) => {
                  const l = logins.find((x) => x.id === v);
                  update(l ? { ...f, login_id: l.id, user: l.user, logins: l.logins, key: l.key } : { ...f, login_id: null });
                }}
              >
                <SelectTrigger id={ids.shared} className="w-full" aria-describedby={`${ids.shared}-hint`}>
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="__own">Its own, set below</SelectItem>
                  {logins.map((l) => (
                    <SelectItem key={l.id} value={l.id}>
                      {l.name} ({l.user})
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </Field>
          )}

          <fieldset disabled={!!shared} className="contents">
          {f.protocol === "serial" ? null : f.protocol === "telnet" ? (
            <p className="text-muted-foreground">The server asks for your user name and password in the terminal. Terminax never types them for you over Telnet.</p>
          ) : f.protocol === "vnc" ? (
            <p className="text-muted-foreground">VNC asks only for the desktop's password, when you connect. You can save it in the Vault then.</p>
          ) : (
          <div className="grid grid-cols-2 gap-[var(--space-sm)]">
            <Field id={ids.user} label="User" error={errors.user}>
              <Input id={ids.user} value={f.user} onChange={(e) => set("user", e.target.value)} placeholder={ssh ? "Your local user name" : desktop ? "Asked when connecting" : f.logins[0] === "anonymous" ? "anonymous" : "Required"} spellCheck={false} autoComplete="off" className="font-mono" {...described(ids.user, errors.user)} />
            </Field>
            {desktop && (
            <Field id={ids.domain} label="Domain" error={errors.domain}>
              <Input id={ids.domain} value={d.domain} onChange={(e) => setD({ domain: e.target.value })} placeholder="None" spellCheck={false} autoComplete="off" className="font-mono" {...described(ids.domain, errors.domain)} />
            </Field>
            )}
            {ssh && (
            <Field id={ids.key} label="Key" error={errors.key} hint={keys.length ? undefined : "Add keys in the Vault tab."}>
              <Select value={f.key ?? "__none"} onValueChange={(v) => set("key", v === "__none" ? null : v)}>
                <SelectTrigger id={ids.key} className="w-full" {...described(ids.key, errors.key, !keys.length)}>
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
            </Field>
            )}
          </div>
          )}

          {isFtp(f.protocol) && (
            <fieldset className="grid gap-[var(--space-3xs)]" aria-describedby={errors.logins ? `${ids.logins}-err` : undefined}>
              <legend className="mb-[var(--space-3xs)] text-foreground">Log in with</legend>
              <div className="flex gap-[var(--space-md)]">
                {(["password", "anonymous"] as const).map((l) => (
                  <label key={l} className="flex items-center gap-[var(--space-xs)]">
                    <input type="radio" name={ids.logins} checked={f.logins[0] === l} onChange={() => set("logins", [l])} className="size-4 accent-[var(--color-accent)]" />
                    {l === "password" ? "Password" : "Anonymous"}
                  </label>
                ))}
              </div>
              {errors.logins && (
                <p id={`${ids.logins}-err`} className="text-[var(--color-error)]">
                  {errors.logins}
                </p>
              )}
            </fieldset>
          )}

          {ssh && (
          <fieldset className="grid gap-[var(--space-3xs)]" aria-describedby={errors.logins ? `${ids.logins}-err` : `${ids.logins}-hint`}>
            <legend className="mb-[var(--space-3xs)] text-foreground">Log in with</legend>
            <LoginMethods value={f.logins} onChange={(v) => set("logins", v)} invalid={!!errors.logins} />
            {errors.logins ? (
              <p id={`${ids.logins}-err`} className="text-[var(--color-error)]">
                {errors.logins}
              </p>
            ) : (
              <p id={`${ids.logins}-hint`} className="text-muted-foreground">
                Tried in this order until one works.
              </p>
            )}
          </fieldset>
          )}
          </fieldset>

          <Field id={ids.name} label="Name" error={errors.name} hint="Shown in the sidebar and on the Tab. Empty uses the host.">
            <Input id={ids.name} value={f.name} onChange={(e) => set("name", e.target.value)} placeholder={f.host.trim() || "prod-web-1"} autoComplete="off" {...described(ids.name, errors.name, true)} />
          </Field>

          <div className={ssh || desktop ? "grid grid-cols-2 gap-[var(--space-sm)]" : "grid"}>
            <Field id={ids.folder} label="Folder" error={errors.folder}>
              <Input id={ids.folder} value={f.folder} onChange={(e) => set("folder", e.target.value)} list={`${id}-folders`} placeholder="None" autoComplete="off" {...described(ids.folder, errors.folder)} />
              <datalist id={`${id}-folders`}>
                {allFolders(profiles).map((x) => (
                  <option key={x} value={x} />
                ))}
              </datalist>
            </Field>
            {(ssh || desktop) && (
            <Field id={ids.jump} label="Jump Host">
              <Select value={f.jump ?? "__none"} onValueChange={(v) => set("jump", v === "__none" ? null : v)}>
                <SelectTrigger id={ids.jump} className="w-full">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="__none">None, connect directly</SelectItem>
                  {jumps.map((p: Profile) => (
                    <SelectItem key={p.id} value={p.id}>
                      {p.name}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </Field>
            )}
          </div>

          {f.protocol !== "serial" && <RouteField route={f.route} protocol={f.protocol} errors={errors} onChange={(r) => set("route", r)} />}

          {desktop && (
            <fieldset className="grid gap-[var(--space-2xs)]">
              <legend className="mb-[var(--space-3xs)] text-foreground">Desktop</legend>
              {f.protocol === "rdp" && (
                <Check id={ids.nla} checked={d.nla} onChange={(nla) => setD({ nla })} label="Network Level Authentication" hint={d.nla ? "The password is checked before the server shows its login screen." : "Off: the server shows its login screen to anyone who connects. Only for servers that cannot do NLA."} />
              )}
              <Check id={ids.clipboard} checked={d.clipboard} onChange={(clipboard) => setD({ clipboard })} label="Share the clipboard" hint={f.protocol === "vnc" ? "Copied text goes both ways, unencrypted like the rest of VNC: whatever you copy, a password too, is sent when the Pane gets focus. Never in a Burner Session." : "Copied text goes both ways. Never in a Burner Session."} />
              {f.protocol === "vnc" && <Check id={ids.viewOnly} checked={d.view_only} onChange={(view_only) => setD({ view_only })} label="View only" hint="Watch the desktop; no keys or pointer are sent." />}
            </fieldset>
          )}

          {ssh && <ForwardsField forwards={f.forwards ?? []} error={errors.forwards} shown={tried} onChange={(fw) => set("forwards", fw)} />}

          {ssh && (
          <>
          <Field id={ids.follow} label="Set up folder following after login" hint="Types a line into the shell so the File Panel can follow cd. It stays out of the shell history.">
            <Select value={f.follow ?? "__none"} onValueChange={(v) => set("follow", v === "__none" ? null : (v as FollowShell))}>
              <SelectTrigger id={ids.follow} className="w-full" aria-describedby={`${ids.follow}-hint`}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="__none">No</SelectItem>
                <SelectItem value="bash">Yes, the shell is bash</SelectItem>
                <SelectItem value="zsh">Yes, the shell is zsh</SelectItem>
              </SelectContent>
            </Select>
          </Field>

          <Field id={ids.x11} label="Forward X11" hint={f.x11?.trusted ? "Remote windows get full access to your display: they can read keystrokes and screen of every window. Only for servers you trust completely." : "Remote programs open windows on your screen. Untrusted keeps them from reading other windows; it needs xauth here."}>
            <Select value={!f.x11 ? "off" : f.x11.trusted ? "trusted" : "untrusted"} onValueChange={(v) => set("x11", v === "off" ? null : { trusted: v === "trusted" })}>
              <SelectTrigger id={ids.x11} className="w-full" aria-describedby={`${ids.x11}-hint`}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="off">Off</SelectItem>
                <SelectItem value="untrusted">On, untrusted</SelectItem>
                <SelectItem value="trusted">On, trusted</SelectItem>
              </SelectContent>
            </Select>
          </Field>
          <Field id={ids.stats} label="Server Stats" hint="CPU, memory, network and disk under the Pane. Runs a read-only command on the server, which shows in its logs.">
            <Select value={f.stats == null ? "default" : f.stats ? "on" : "off"} onValueChange={(v) => set("stats", v === "default" ? null : v === "on")}>
              <SelectTrigger id={ids.stats} className="w-full" aria-describedby={`${ids.stats}-hint`}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="default">Default ({serverStats ? "on" : "off"}, from Settings)</SelectItem>
                <SelectItem value="on">On</SelectItem>
                <SelectItem value="off">Off</SelectItem>
              </SelectContent>
            </Select>
          </Field>
          </>
          )}

          {!isFtp(f.protocol) && !desktop && (
          <>
          <Field id={ids.log} label="Session log" hint={`Saves what each Session from this Profile shows, never a Burner one. ${LOG_NOTE}`}>
            <Select value={!f.log ? "off" : f.log.raw ? "raw" : f.log.stamps ? "stamps" : "plain"} onValueChange={(v) => set("log", v === "off" ? null : { folder: f.log?.folder ?? "", raw: v === "raw", stamps: v === "stamps" })}>
              <SelectTrigger id={ids.log} className="w-full" aria-describedby={`${ids.log}-hint`}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="off">Off</SelectItem>
                <SelectItem value="plain">Plain text</SelectItem>
                <SelectItem value="stamps">Plain text, each line timed</SelectItem>
                <SelectItem value="raw">Raw, for replay</SelectItem>
              </SelectContent>
            </Select>
          </Field>
          {f.log && (
            <Field id={ids.logFolder} label="Log folder" error={errors.log}>
              <div className="flex gap-[var(--space-2xs)]">
                <Input id={ids.logFolder} className="font-mono" value={f.log.folder} onChange={(e) => set("log", { ...f.log!, folder: e.target.value })} spellCheck={false} autoComplete="off" {...described(ids.logFolder, errors.log, false)} />
                <Button type="button" variant="outline" onClick={() => void pickDownloadFolder(f.log!.folder || null).then((d) => d && set("log", { ...f.log!, folder: d }))}>
                  Choose…
                </Button>
              </div>
            </Field>
          )}
          </>
          )}

          <Field id={ids.tags} label="Tags" error={errors.tags} hint="Separated by commas.">
            <Input id={ids.tags} value={f.tags} onChange={(e) => set("tags", e.target.value)} placeholder="web, eu-west" autoComplete="off" {...described(ids.tags, errors.tags, true)} />
          </Field>

          <fieldset className="grid gap-[var(--space-3xs)]">
            <legend className="mb-[var(--space-3xs)] text-foreground">Colour</legend>
            <div className="flex flex-wrap gap-[var(--space-2xs)]">
              {[null, ...SWATCHES].map((c) => (
                <label key={c ?? "none"} className="relative grid size-7 cursor-pointer place-items-center">
                  <input type="radio" name={`${id}-color`} className="peer sr-only" checked={f.color === c} onChange={() => set("color", c)} aria-label={c ?? "No colour"} />
                  <span
                    aria-hidden
                    className="size-5 rounded-full border border-border peer-checked:outline-2 peer-checked:outline-offset-2 peer-checked:outline-foreground peer-focus-visible:outline-2 peer-focus-visible:outline-offset-2 peer-focus-visible:outline-[var(--color-focus)]"
                    style={c ? { background: c, borderColor: "transparent" } : { background: "repeating-linear-gradient(135deg, transparent 0 3px, var(--color-rule) 3px 4px)" }}
                  />
                </label>
              ))}
            </div>
          </fieldset>

          {saveError && (
            <p role="alert" className="text-[var(--color-error)]">
              {saveError}
            </p>
          )}

          <DialogFooter>
            <Button type="button" variant="outline" onClick={onClose}>
              Cancel
            </Button>
            <Button type="submit" disabled={busy}>
              {busy ? "Saving…" : mode === "new" ? "Create Profile" : "Save"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

export function DeleteDialog({ profile, onClose, onDeleted }: { profile: Profile; onClose: () => void; onDeleted?: () => void }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const remove = async () => {
    setBusy(true);
    try {
      await useStore.getState().deleteProfile(profile.id);
      onClose();
      onDeleted?.();
    } catch (e) {
      setError(message(e));
      setBusy(false);
    }
  };
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent showCloseButton={false} role="alertdialog">
        <DialogHeader>
          <DialogTitle>Delete {profile.name}?</DialogTitle>
          <DialogDescription>It is removed from the Vault. Sessions already open from it keep running.</DialogDescription>
        </DialogHeader>
        {error && (
          <p role="alert" className="text-[var(--color-error)]">
            {error}
          </p>
        )}
        <DialogFooter>
          <Button variant="outline" onClick={onClose} autoFocus>
            Cancel
          </Button>
          <Button variant="destructive" onClick={() => void remove()} disabled={busy}>
            {busy ? "Deleting…" : "Delete"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function Check({ id, checked, onChange, label, hint }: { id: string; checked: boolean; onChange: (v: boolean) => void; label: string; hint: string }) {
  return (
    <div className="grid grid-cols-[auto_1fr] items-start gap-x-[var(--space-xs)]">
      <input id={id} type="checkbox" checked={checked} onChange={(e) => onChange(e.target.checked)} aria-describedby={`${id}-hint`} className="mt-[3px] size-4 accent-[var(--color-accent)] focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-[var(--color-focus)]" />
      <label htmlFor={id} className="text-foreground">
        {label}
      </label>
      <p id={`${id}-hint`} className="col-start-2 text-muted-foreground">
        {hint}
      </p>
    </div>
  );
}
