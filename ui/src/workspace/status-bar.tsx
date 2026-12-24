import { useEffect, useState } from "react";
import { homeDir } from "@tauri-apps/api/path";
import { inTauri } from "@/lib/ipc";
import { LOGINS, protocolTag } from "@/profiles/model";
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
          <span className={profile ? "truncate font-mono" : undefined}>{profile ? `${profile.user ? `${profile.user}@` : ""}${profile.host}:${profile.port}` : "Local shell"}</span>
        )}
        {profile && profile.protocol && profile.protocol !== "ssh" && (
          <span className={profile.protocol.startsWith("ftps") ? undefined : "text-foreground"} title={profile.protocol.startsWith("ftps") ? "Encrypted with TLS" : "Not encrypted: anyone on the network path can read this Session"}>
            {protocolTag(profile.protocol)} · {profile.protocol.startsWith("ftps") ? "encrypted" : "not encrypted"}
          </span>
        )}
        {info?.login && !info.exited && <span title="How this Session logged in">{LOGINS.find(([l]) => l === info.login)?.[1].toLowerCase()}</span>}
        {info?.exited && <span className="text-foreground">ended{info.exitCode !== null && info.exitCode !== undefined ? `, code ${info.exitCode}` : ""}</span>}
      </div>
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
      <TransferSummary className={seg} />
      <div className={seg}>{themeName}</div>
    </footer>
  );
}
