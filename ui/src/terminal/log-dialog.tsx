// "Log this Session…" (M6-06): where and how one open Pane's Session is logged.

import { useEffect, useId, useState } from "react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { pickDownloadFolder } from "@/files/ipc";
import { useStore } from "@/store";
import { getHost } from "./host";
import { startLog, useLogs } from "./logs";

export const LOG_NOTE = "Logs are plain files, not encrypted: anything the Session shows, including a password a prompt echoes, ends up in them.";

export function LogDialog() {
  const pane = useLogs((s) => s.asking);
  const profile = useStore((s) => (pane ? s.paneProfiles[pane] : undefined));
  const [folder, setFolder] = useState("");
  const [raw, setRaw] = useState(false);
  const [stamps, setStamps] = useState(false);
  const id = useId();
  useEffect(() => {
    if (!pane) return;
    setFolder(profile?.log?.folder ?? useStore.getState().config.files.download_dir ?? "");
    setRaw(profile?.log?.raw ?? false);
    setStamps(profile?.log?.stamps ?? false);
  }, [pane, profile]);
  if (!pane) return null;
  const close = () => useLogs.setState({ asking: null });
  const session = getHost(pane)?.session ?? null;
  const start = async () => {
    if (session === null || !folder) return;
    close();
    await startLog(pane, session, profile?.name ?? "local-shell", { folder, raw, stamps });
  };
  return (
    <Dialog open onOpenChange={(o) => !o && close()}>
      <DialogContent className="sm:max-w-[32rem]">
        <DialogHeader>
          <DialogTitle className="text-[length:var(--text-lg)]">Log this Session</DialogTitle>
          <DialogDescription>Saves what this Pane shows from now on, until you stop it or the Session ends. {LOG_NOTE}</DialogDescription>
        </DialogHeader>
        <form
          className="grid gap-[var(--space-sm)]"
          onSubmit={(e) => {
            e.preventDefault();
            void start();
          }}
        >
          <div className="grid gap-[var(--space-3xs)]">
            <Label htmlFor={`${id}-folder`}>Folder</Label>
            <div className="flex gap-[var(--space-2xs)]">
              <Input id={`${id}-folder`} className="font-mono" value={folder} onChange={(e) => setFolder(e.target.value)} spellCheck={false} autoComplete="off" required />
              <Button type="button" variant="outline" onClick={() => void pickDownloadFolder(folder || null).then((d) => d && setFolder(d))}>
                Choose…
              </Button>
            </div>
          </div>
          <div className="flex items-center justify-between gap-[var(--space-sm)]">
            <Label htmlFor={`${id}-raw`} className="grid gap-[var(--space-3xs)]">
              Raw
              <span className="font-normal text-muted-foreground">Keep the escape codes, to replay it in a terminal. Off: text as it read on screen.</span>
            </Label>
            <Switch id={`${id}-raw`} checked={raw} onCheckedChange={setRaw} />
          </div>
          <div className="flex items-center justify-between gap-[var(--space-sm)]">
            <Label htmlFor={`${id}-stamps`} className="grid gap-[var(--space-3xs)]">
              Timestamps
              <span className="font-normal text-muted-foreground">The time (UTC) at the start of each line. Plain logs only.</span>
            </Label>
            <Switch id={`${id}-stamps`} checked={stamps && !raw} disabled={raw} onCheckedChange={setStamps} />
          </div>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={close}>
              Cancel
            </Button>
            <Button type="submit" disabled={!folder || session === null}>
              Start logging
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
