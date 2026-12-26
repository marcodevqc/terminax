// Editing several Profiles at once (M6-08): only the fields shared by design, and only those the
// user changes. A field whose values differ shows as mixed and stays as each Profile has it.

import { useId, useState, type FormEvent, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { useStore } from "@/store";
import { bulkApply, MIXED, shared, type BulkField, type Profile } from "./model";
import { SWATCHES } from "./profile-dialog";

const KEEP = "__keep";

function Row({ id, label, children, hint }: { id: string; label: string; children: ReactNode; hint?: string }) {
  return (
    <div className="grid gap-[var(--space-3xs)]">
      <label htmlFor={id} className="text-foreground">
        {label}
      </label>
      {children}
      {hint && <p id={`${id}-hint`} className="text-muted-foreground">{hint}</p>}
    </div>
  );
}

export function BulkEdit({ profiles, onClose }: { profiles: Profile[]; onClose: () => void }) {
  const id = useId();
  const logins = useStore((s) => s.logins) ?? [];
  const [patch, setPatch] = useState<Partial<Pick<Profile, BulkField>>>({});
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const ssh = profiles.filter((p) => (p.protocol ?? "ssh") === "ssh").length;
  const now = <K extends BulkField>(k: K) => shared(profiles, k);
  const keep = (k: BulkField) => (now(k) === MIXED ? "Unchanged (mixed)" : "Unchanged");
  const edit = <K extends BulkField>(k: K, v: Profile[K] | typeof KEEP) =>
    setPatch((p) => {
      const { [k]: _old, ...rest } = p;
      return v === KEEP ? rest : { ...rest, [k]: v };
    });
  const text = (k: "folder" | "tags") => {
    if (k in patch) return k === "tags" ? (patch.tags ?? []).join(", ") : (patch.folder ?? "");
    const v = now(k);
    return v === MIXED ? "" : k === "tags" ? (v as string[]).join(", ") : (v as string);
  };

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (patch.tags?.some((t) => t.length > 32) || (patch.tags?.length ?? 0) > 32) return setError("Up to 32 tags of up to 32 characters each.");
    setBusy(true);
    try {
      await useStore.getState().saveProfiles(bulkApply(profiles, patch, logins));
      onClose();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };
  const changed = Object.keys(patch).length;

  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="sm:max-w-[32rem]">
        <DialogHeader>
          <DialogTitle className="text-[length:var(--text-lg)]">Edit {profiles.length} Profiles</DialogTitle>
          <DialogDescription>Only what you change is saved; a mixed field stays as each Profile has it.</DialogDescription>
        </DialogHeader>
        <form onSubmit={submit} noValidate className="grid gap-[var(--space-sm)]" aria-busy={busy}>
          <div className="grid grid-cols-2 gap-[var(--space-sm)]">
            <Row id={`${id}-folder`} label="Folder">
              <Input id={`${id}-folder`} value={text("folder")} placeholder={now("folder") === MIXED ? "Mixed" : "None"} onChange={(e) => edit("folder", e.target.value)} autoComplete="off" />
            </Row>
            <Row id={`${id}-tags`} label="Tags">
              <Input
                id={`${id}-tags`}
                value={text("tags")}
                placeholder={now("tags") === MIXED ? "Mixed" : "None"}
                onChange={(e) =>
                  edit(
                    "tags",
                    e.target.value
                      .split(",")
                      .map((t) => t.trim())
                      .filter(Boolean),
                  )
                }
                autoComplete="off"
              />
            </Row>
          </div>
          <div className="grid grid-cols-2 gap-[var(--space-sm)]">
            <Row id={`${id}-color`} label="Colour">
              <Select value={"color" in patch ? (patch.color ?? "__none") : KEEP} onValueChange={(v) => edit("color", v === KEEP ? KEEP : v === "__none" ? null : v)}>
                <SelectTrigger id={`${id}-color`} className="w-full">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value={KEEP}>{keep("color")}</SelectItem>
                  <SelectItem value="__none">None</SelectItem>
                  {SWATCHES.map((c) => (
                    <SelectItem key={c} value={c}>
                      <span className="inline-block size-3 rounded-full" style={{ background: c }} aria-hidden /> <span className="font-mono">{c}</span>
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </Row>
            <Row id={`${id}-stats`} label="Server Stats">
              <Select value={"stats" in patch ? (patch.stats == null ? "default" : patch.stats ? "on" : "off") : KEEP} onValueChange={(v) => edit("stats", v === KEEP ? KEEP : v === "default" ? null : v === "on")}>
                <SelectTrigger id={`${id}-stats`} className="w-full">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value={KEEP}>{keep("stats")}</SelectItem>
                  <SelectItem value="default">Default, from Settings</SelectItem>
                  <SelectItem value="on">On</SelectItem>
                  <SelectItem value="off">Off</SelectItem>
                </SelectContent>
              </Select>
            </Row>
          </div>
          <Row id={`${id}-route`} label="Route" hint="A SOCKS5 proxy is set per Profile. FTP Profiles never use Tor.">
            <Select value={"route" in patch ? (patch.route?.kind ?? "direct") : KEEP} onValueChange={(v) => edit("route", v === KEEP ? KEEP : v === "tor" ? { kind: "tor" } : { kind: "direct" })}>
              <SelectTrigger id={`${id}-route`} className="w-full" aria-describedby={`${id}-route-hint`}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value={KEEP}>{keep("route")}</SelectItem>
                <SelectItem value="direct">Direct</SelectItem>
                <SelectItem value="tor">Through Tor</SelectItem>
              </SelectContent>
            </Select>
          </Row>
          {ssh > 0 && (
            <Row id={`${id}-login`} label="Login" hint={ssh < profiles.length ? `Applies to the ${ssh} SSH Profiles only.` : undefined}>
              <Select value={"login_id" in patch ? (patch.login_id ?? "__own") : KEEP} onValueChange={(v) => edit("login_id", v === KEEP ? KEEP : v === "__own" ? null : v)}>
                <SelectTrigger id={`${id}-login`} className="w-full" aria-describedby={ssh < profiles.length ? `${id}-login-hint` : undefined}>
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value={KEEP}>{keep("login_id")}</SelectItem>
                  <SelectItem value="__own">Each its own</SelectItem>
                  {logins.map((l) => (
                    <SelectItem key={l.id} value={l.id}>
                      {l.name} ({l.user})
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </Row>
          )}
          {error && (
            <p role="alert" className="text-[var(--color-error)]">
              {error}
            </p>
          )}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={onClose}>
              Cancel
            </Button>
            <Button type="submit" disabled={!changed || busy}>
              {changed ? `Save ${changed} ${changed === 1 ? "change" : "changes"}` : "Nothing changed"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
