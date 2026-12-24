// An FTP or FTPS Profile's Pane: a full-width File Panel and no terminal (M4-04). Its login goes
// through the same overlay as SSH (plaintext warning, certificate question, password prompt).

import { useEffect } from "react";
import { failureState, sshPromptAnswer } from "@/lib/ipc";
import { useStore } from "@/store";
import { remotes, type Remote } from "@/terminal/host";
import { SshOverlay } from "@/terminal/ssh-overlay";
import { FilePanel } from "./file-panel";
import { ftpOpen, sftpClose } from "./ipc";
import { adoptFs, unfinished, useFiles } from "./store";

class FtpConnector implements Remote {
  private busy = false;
  /** The plaintext warning was just accepted; it is shown again on every connect the user starts. */
  private justAccepted = false;
  /** Accepted once in this Pane: an automatic reconnect after a drop does not ask again. */
  private plainAccepted = false;
  private promptId: number | null = null;
  disposed = false;

  constructor(private paneId: string) {}

  private info(i: Parameters<ReturnType<typeof useStore.getState>["setPaneInfo"]>[1]) {
    if (!this.disposed) useStore.getState().setPaneInfo(this.paneId, i);
  }

  /** (Re)connect. `again`: after a dropped connection, the warning was already accepted. */
  async connectSsh(again = false) {
    const p = useStore.getState().paneProfiles[this.paneId];
    if (!p || this.busy || this.disposed) return;
    if (p.protocol === "ftp" && !p.plain_ok && !this.justAccepted && !again) return this.info({ ssh: { phase: "plain" }, session: null });
    this.justAccepted = false;
    this.busy = true;
    this.info({ ssh: { phase: "connecting", again }, exited: false });
    try {
      const s = await ftpOpen(
        { ...p, protocol: p.protocol ?? "ftp" },
        this.plainAccepted,
        (id, prompt) => {
          if (this.disposed) return void sshPromptAnswer(id, null);
          this.promptId = id;
          this.info({ ssh: { phase: "prompt", id, prompt } });
        },
        useStore.getState().paneOpts[this.paneId],
        (tor) => this.info({ tor }),
      );
      if (this.disposed) return void sftpClose(s.id);
      await adoptFs(this.paneId, s);
      this.info({ ssh: null, tor: null, session: s.id, settled: true, cwd: null });
      if (!useStore.getState().paneOpts[this.paneId]?.burner) void useStore.getState().refreshRecent();
    } catch (e) {
      this.info({ ssh: failureState(e), tor: null });
    } finally {
      this.busy = false;
      this.promptId = null;
    }
  }

  connectPlain() {
    this.justAccepted = this.plainAccepted = true;
    void this.connectSsh();
  }

  answerPrompt(id: number, answer: { values: string[]; save: boolean } | null) {
    if (id !== this.promptId) return;
    this.promptId = null;
    if (answer) this.info({ ssh: { phase: "authenticating" } });
    void sshPromptAnswer(id, answer);
  }
}

export function FtpPane({ paneId, active }: { paneId: string; active: boolean }) {
  const profile = useStore((s) => s.paneProfiles[paneId]);
  const ssh = useStore((s) => s.panes[paneId]?.ssh ?? null);
  // A Transfer of this Pane waits after its connection dropped: log in again, and it resumes.
  const waiting = useFiles((s) => Object.values(s.transfers).some((v) => v.group === paneId && unfinished(v) && v.state.kind === "waiting"));

  useEffect(() => {
    const c = new FtpConnector(paneId);
    remotes.set(paneId, c);
    const phase = useStore.getState().panes[paneId]?.ssh?.phase;
    if (phase !== "restored" && phase !== "missing") void c.connectSsh();
    return () => {
      c.disposed = true;
      remotes.delete(paneId);
    };
  }, [paneId]);

  // Once per drop: a Transfer still waiting after the new login is left for the user, never retried in a loop.
  useEffect(() => {
    if (!waiting) return;
    const t = setTimeout(() => {
      if (!useStore.getState().panes[paneId]?.ssh) void (remotes.get(paneId) as FtpConnector | undefined)?.connectSsh(true);
    }, 1500);
    return () => clearTimeout(t);
  }, [waiting, paneId]);

  return (
    <div className="relative flex h-full w-full min-w-0">
      <FilePanel paneId={paneId} active={active} full />
      {profile && ssh && <SshOverlay paneId={paneId} profile={profile} state={ssh} active={active} />}
    </div>
  );
}
