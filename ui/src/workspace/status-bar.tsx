import { useEffect, useState } from "react";
import { useSnippets } from "@/snippets/store";
import { fileName, useLogs } from "@/terminal/logs";
import { useShallow } from "zustand/react/shallow";
import { describe, useEdits } from "@/files/edits";
import { homeDir } from "@tauri-apps/api/path";
import { inTauri } from "@/lib/ipc";
import { LOGINS, protocolTag, routeLabel, serialSummary, sessionRoute } from "@/profiles/model";
import { ForwardsPopover } from "./forwards-popover";
import { BURNER_NOTE } from "@/profiles/quick-connect";
import { shown } from "./broadcast";
import { paneIds } from "./layout";
import { activeTheme, useStore } from "@/store";
import { prettyPath } from "@/terminal/shell-integration";
import { TransferSummary } from "@/files/transfer-drawer";

function useFps(on: boolean) {
  const [fps, setFps] = useState(0);
  useEffect(() => {
    if (!on) return;
    let frames = 0;
    let raf = 0;
    let start = performance.now();
    const tick = (t: number) => {
      frames++;
      if (t - start >= 1000) {
        setFps(Math.round((frames * 1000) / (t - start)));
        frames = 0;
        start = t;
      }
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [on]);
  return fps;
}

let home: string | null = null;
if (inTauri) void homeDir().then((h) => (home = h));

const seg = "flex items-center gap-[var(--space-2xs)] px-[var(--space-sm)] whitespace-nowrap";

export function StatusBar() {
  const info = useStore((s) => {
    const t = s.tabs.find((t) => t.id === s.activeTab);
    return t?.kind === "terminal" ? s.panes[t.activePane] : undefined;
  });
  const profile = useStore((s) => {
    const t = s.tabs.find((t) => t.id === s.activeTab);
    return t?.kind === "terminal" ? s.paneProfiles[t.activePane] : undefined;
  });
  const tls = !!profile && (profile.protocol?.startsWith("ftps") || profile.protocol === "rdp");
  const paneId = useStore((s) => {
    const t = s.tabs.find((t) => t.id === s.activeTab);
    return t?.kind === "terminal" ? t.activePane : null;
  });
  const opts = useStore((s) => (paneId ? s.paneOpts[paneId] : undefined));
  const editing = useEdits(useShallow((s) => Object.values(s.list).filter((e) => e.pane === paneId)));
  const editNote = describe(editing);
  const log = useLogs((s) => (paneId ? s.on[paneId] : undefined));
  const recording = useSnippets((s) => s.recording);
  const playing = useSnippets((s) => s.playing);
  const macroError = useSnippets((s) => s.macroError);
  const mini = "rounded-[var(--radius-sm)] px-1 text-foreground underline-offset-2 hover:underline focus-visible:outline-2 focus-visible:outline-[var(--color-focus)]";
  const logError = useLogs((s) => (paneId && s.error?.pane === paneId ? s.error.text : null));
  const profiles = useStore((s) => s.profiles);
  const via = profile ? routeLabel(sessionRoute(profile, profiles, opts?.torOnce)) : null;
  const broadcasting = useStore((s) => {
    const t = s.tabs.find((t) => t.id === s.activeTab);
    return t?.kind === "terminal" ? shown(s.broadcast[t.id] ?? [], paneIds(t.layout)).length : 0;
  });
  const themeName = useStore((s) => (s.themes.length ? activeTheme(s).name : ""));
  const hud = useStore((s) => s.hud);
  const zoomed = useStore((s) => s.tabs.some((t) => t.id === s.activeTab && t.kind === "terminal" && t.zoomed));
  const saveError = useStore((s) => s.saveError);
  const fps = useFps(hud);

  return (
    <footer className="flex h-[var(--h-statusbar)] min-w-0 items-stretch border-t border-border bg-card text-xs text-muted-foreground">
      <div className={`${seg} min-w-0 flex-1`}>
        {info?.cwd ? (
          <span className="truncate font-mono" title={info.cwd}>
            {prettyPath(info.cwd, home)}
          </span>
        ) : (
          <span className={profile ? "truncate font-mono" : undefined}>{profile?.serial ? serialSummary(profile.serial) : profile ? `${profile.user ? `${profile.user}@` : ""}${profile.host}:${profile.port}` : "Local shell"}</span>
        )}
        {profile && profile.protocol && profile.protocol !== "ssh" && profile.protocol !== "serial" && (
          <span className={tls ? undefined : "text-foreground"} title={tls ? "Encrypted with TLS" : "Not encrypted: anyone on the network path can read this Session"}>
            {protocolTag(profile.protocol)} · {tls ? "encrypted" : profile.protocol === "vnc" && profile.jump ? "inside SSH up to the Jump Host" : "not encrypted"}
          </span>
        )}
        {via && <span className="text-foreground" title="How this Session reaches its host">{via}</span>}
        {opts?.burner && (
          <span className="rounded-[var(--radius-sm)] border border-[var(--color-accent)] px-1 text-[var(--color-accent)]" title={`Burner Session. ${BURNER_NOTE}`}>
            Burner
          </span>
        )}
        {typeof info?.x11 === "number" && !info.exited && (
          <span title={`X11 forwarding${profile?.x11?.trusted ? ", trusted" : ""}: ${info.x11} window connection${info.x11 === 1 ? "" : "s"} open`}>
            X11{info.x11 ? ` · ${info.x11}` : ""}
          </span>
        )}
        {info?.login && !info.exited && <span title="How this Session logged in">{LOGINS.find(([l]) => l === info.login)?.[1].toLowerCase()}</span>}
        {info?.exited && <span className="text-foreground">ended{info.exitCode !== null && info.exitCode !== undefined ? `, code ${info.exitCode}` : ""}</span>}
      </div>
      {log && (
        <div className={`${seg} text-[var(--color-accent)]`} title={`Logging to ${log.path}`}>
          Logging to {fileName(log.path)}
        </div>
      )}
      {logError && (
        <div role="alert" className={`${seg} text-[var(--color-error)]`}>
          Not logging: {logError}
        </div>
      )}
      {recording && (
        <div className={`${seg} gap-[var(--space-2xs)] text-[var(--color-error)]`}>
          <span aria-live="polite">
            Recording Macro · {recording.lines} {recording.lines === 1 ? "line" : "lines"}
          </span>
          <button type="button" className={mini} title="Before the next line, wait for the text the cursor's line shows now" onClick={() => useSnippets.getState().addWait()}>
            Wait for this
          </button>
          <button type="button" className={mini} onClick={() => useSnippets.getState().stopRecording()}>
            Stop
          </button>
        </div>
      )}
      {playing && (
        <div className={`${seg} gap-[var(--space-2xs)] text-[var(--color-accent)]`}>
          <span aria-live="polite" className="max-w-[24rem] truncate">
            {playing.name} {playing.at}/{playing.total}
            {playing.waiting ? `, waiting for “${playing.waiting}”` : ""}
          </span>
          <button type="button" className={mini} onClick={() => useSnippets.getState().stopMacro()}>
            Stop
          </button>
        </div>
      )}
      {macroError && (
        <div role="alert" className={`${seg} gap-[var(--space-2xs)] text-[var(--color-error)]`}>
          <span className="max-w-[28rem] truncate" title={macroError}>
            Macro stopped. {macroError}
          </span>
          <button type="button" className={mini} aria-label="Dismiss" onClick={() => useSnippets.setState({ macroError: null })}>
            ×
          </button>
        </div>
      )}
      {editNote && (
        <div className={`${seg} text-foreground`} title="Each save in your editor goes back to the server">
          {editNote}
        </div>
      )}
      {broadcasting > 0 && (
        <div className={`${seg} font-medium text-[var(--color-accent)]`} title="Typing in a marked Pane goes to every marked Pane. Ctrl+Shift+A stops it for all.">
          Broadcast to {broadcasting} {broadcasting === 1 ? "Pane" : "Panes"}
        </div>
      )}
      <span className="sr-only" aria-live="polite">
        {broadcasting > 0 ? `Broadcast Input to ${broadcasting} ${broadcasting === 1 ? "Pane" : "Panes"}` : ""}
      </span>
      {saveError && (
        <div role="alert" className={`${seg} text-[var(--color-error)]`}>
          Settings not saved: {saveError}
        </div>
      )}
      {hud && (
        <div className={`${seg} tabular-nums text-foreground`} aria-label="Performance readout">
          <span>{fps} fps</span>
          <span className="text-muted-foreground">echo</span>
          <span>{info?.latencyMs != null ? `${info.latencyMs.toFixed(1)} ms` : "type to measure"}</span>
        </div>
      )}
      {zoomed && (
        <div className={`${seg} text-foreground`} title="Other panes keep running. Ctrl+Shift+Z restores the layout.">
          Pane maximized
        </div>
      )}
      {info?.cols ? (
        <div className={`${seg} tabular-nums`} title="Columns by rows">
          {info.cols} × {info.rows}
        </div>
      ) : null}
      {info?.renderer && (
        <div className={seg} title={info.renderer === "dom" ? "WebGL unavailable or disabled; using the DOM renderer" : "GPU renderer"}>
          {info.renderer === "webgl" ? "WebGL" : "DOM renderer"}
        </div>
      )}
      {paneId && profile && (profile.protocol ?? "ssh") === "ssh" && <ForwardsPopover key={paneId} paneId={paneId} className={seg} />}
      <TransferSummary className={seg} />
      <div className={seg}>{themeName}</div>
    </footer>
  );
}
