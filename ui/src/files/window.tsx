// Window-level parts of files: dropping desktop files onto a File Panel, and asking before
// the app quits with Transfers unfinished.

import { useEffect, useState } from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { inTauri } from "@/lib/ipc";
import { useStore } from "@/store";
import { flushWorkspace } from "@/workspace/persist";
import { transfersKeep } from "./ipc";
import { unfinished, useFiles } from "./store";

/** The drop target under a point: a folder row or a panel, marked `data-upload`. */
function targetAt(x: number, y: number): HTMLElement | null {
  const r = window.devicePixelRatio || 1;
  return document.elementFromPoint(x / r, y / r)?.closest<HTMLElement>("[data-upload][data-upload-pane]") ?? null;
}

export function useDesktopDrop() {
  useEffect(() => {
    if (!inTauri) return;
    let over: HTMLElement | null = null;
    const mark = (el: HTMLElement | null) => {
      if (el === over) return;
      over?.removeAttribute("data-upload-over");
      el?.setAttribute("data-upload-over", "");
      over = el;
    };
    const off = getCurrentWebview().onDragDropEvent(({ payload: p }) => {
      if (p.type === "leave") return mark(null);
      const el = targetAt(p.position.x, p.position.y);
      if (p.type !== "drop") return mark(el);
      mark(null);
      if (el && p.paths.length) void useFiles.getState().upload(el.dataset.uploadPane!, el.dataset.upload!, p.paths);
    });
    return () => void off.then((f) => f());
  }, []);
}

/** Closing with Transfers unfinished asks first; kept ones are offered again next time. */
export function CloseGuard() {
  const [asking, setAsking] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (!inTauri) return;
    const off = getCurrentWindow().onCloseRequested(async (e) => {
      const n = Object.values(useFiles.getState().transfers).filter(unfinished).length;
      if (!n) return flushWorkspace();
      e.preventDefault();
      setError(null);
      setAsking(n);
    });
    return () => void off.then((f) => f());
  }, []);

  if (asking === null) return null;
  const unlocked = useStore.getState().vault?.unlocked ?? false;
  const quit = () => void getCurrentWindow().destroy();
  return (
    <Dialog open onOpenChange={(o) => !o && setAsking(null)}>
      <DialogContent className="sm:max-w-[28rem]">
        <DialogHeader>
          <DialogTitle className="text-[length:var(--text-lg)]">
            {asking === 1 ? "A transfer is" : `${asking} transfers are`} not finished
          </DialogTitle>
          <DialogDescription>
            {unlocked
              ? "Keep them, and Terminax offers to resume them the next time you connect to the same Profile. They are kept in your Vault."
              : "The Vault is locked, so they cannot be kept for next time. Unlock it first to keep them, or quit and lose them."}
          </DialogDescription>
        </DialogHeader>
        {error && (
          <p role="alert" className="text-[var(--color-error)]">
            {error}
          </p>
        )}
        <DialogFooter>
          <Button type="button" variant="outline" onClick={() => setAsking(null)} autoFocus>
            Cancel
          </Button>
          <Button type="button" variant={unlocked ? "outline" : "destructive"} onClick={quit}>
            Quit without them
          </Button>
          {unlocked && (
            <Button
              type="button"
              disabled={busy}
              onClick={() => {
                setBusy(true);
                transfersKeep().then(quit, (e) => (setBusy(false), setError(String(e))));
              }}
            >
              {busy ? "Keeping…" : "Keep and quit"}
            </Button>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
