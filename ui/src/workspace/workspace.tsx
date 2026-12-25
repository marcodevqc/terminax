import { Fragment, useRef } from "react";
import { useStore, type TerminalTab } from "@/store";
import { TerminalPane } from "@/terminal/terminal-pane";
import { FilePanel } from "@/files/file-panel";
import { FtpPane } from "@/files/ftp-pane";
import { DesktopPane } from "@/desktop/desktop-pane";
import { isDesktop, isFtp } from "@/profiles/model";
import { BURNER_NOTE } from "@/profiles/quick-connect";
import { useFiles } from "@/files/store";
import { paneIds, type LayoutNode, type SplitNode } from "./layout";

function Divider({ split, index }: { split: SplitNode; index: number }) {
  const ref = useRef<HTMLDivElement>(null);
  const row = split.dir === "row";

  const onPointerDown = (e: React.PointerEvent) => {
    const parent = ref.current?.parentElement;
    if (!parent) return;
    e.preventDefault();
    const el = e.currentTarget as HTMLElement;
    el.setPointerCapture(e.pointerId);
    const total = row ? parent.clientWidth : parent.clientHeight;
    let last = row ? e.clientX : e.clientY;
    const move = (ev: PointerEvent) => {
      const pos = row ? ev.clientX : ev.clientY;
      useStore.getState().resizeSplit(split.id, index, (pos - last) / total);
      last = pos;
    };
    const up = () => {
      el.removeEventListener("pointermove", move);
      el.removeEventListener("pointerup", up);
    };
    el.addEventListener("pointermove", move);
    el.addEventListener("pointerup", up);
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    const step = e.shiftKey ? 0.1 : 0.02;
    const back = row ? "ArrowLeft" : "ArrowUp";
    const fwd = row ? "ArrowRight" : "ArrowDown";
    if (e.key === back || e.key === fwd) {
      e.preventDefault();
      useStore.getState().resizeSplit(split.id, index, e.key === fwd ? step : -step);
    }
  };

  return (
    <div
      ref={ref}
      role="separator"
      tabIndex={0}
      aria-orientation={row ? "vertical" : "horizontal"}
      aria-label="Resize panes"
      aria-valuenow={Math.round((split.sizes[index] ?? 0) * 100)}
      aria-valuemin={8}
      aria-valuemax={92}
      onPointerDown={onPointerDown}
      onKeyDown={onKeyDown}
      className={[
        "group relative z-[var(--z-raised)] shrink-0 bg-border outline-none",
        row ? "w-px cursor-col-resize" : "h-px cursor-row-resize",
      ].join(" ")}
    >
      {/* A wider invisible grab area, and an accent line while dragging or focused. */}
      <span aria-hidden className={row ? "absolute inset-y-0 -left-[3px] -right-[3px]" : "absolute inset-x-0 -top-[3px] -bottom-[3px]"} />
      <span
        aria-hidden
        className={[
          "pointer-events-none absolute bg-[var(--color-accent)] opacity-0 transition-opacity duration-[var(--dur-micro)] group-hover:opacity-60 group-focus-visible:opacity-100 group-focus-visible:transition-none group-active:opacity-100",
          row ? "inset-y-0 -left-px w-[3px]" : "inset-x-0 -top-px h-[3px]",
        ].join(" ")}
      />
    </div>
  );
}

/** A Pane, and its File Panel beside it when open. */
function PaneSlot({ id, tab, visible, multi }: { id: string; tab: TerminalTab; visible: boolean; multi: boolean }) {
  const files = useFiles((s) => s.open[id] ?? false);
  const ftp = useStore((s) => isFtp(s.paneProfiles[id]?.protocol ?? "ssh"));
  const desktop = useStore((s) => isDesktop(s.paneProfiles[id]?.protocol ?? "ssh"));
  const active = tab.activePane === id;
  const burner = useStore((s) => !!s.paneOpts[id]?.burner);
  const broadcasting = useStore((s) => s.broadcast[tab.id]?.includes(id) ?? false);
  const badges = (burner || broadcasting) && (
    <>
    {broadcasting && <div aria-hidden className="pointer-events-none absolute inset-0 z-[var(--z-raised)] shadow-[inset_0_0_0_2px_var(--color-accent)]" />}
    <div className="pointer-events-none absolute right-[var(--space-sm)] top-[var(--space-2xs)] z-[var(--z-raised)] flex gap-[var(--space-2xs)] text-[length:var(--text-xs)]">
      {broadcasting && (
        <button type="button" className="pointer-events-auto rounded-[var(--radius-sm)] bg-[var(--color-accent)] px-1.5 font-medium text-[var(--color-accent-ink)] focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-[var(--color-focus)]" onClick={() => useStore.getState().toggleBroadcast(id)} title="Typing here goes to every Pane marked Broadcast. Click to leave this Pane out.">
          Broadcast
        </button>
      )}
      {burner && (
        <span className="rounded-[var(--radius-sm)] border border-[var(--color-accent)] bg-background px-1.5 text-[var(--color-accent)]" title={BURNER_NOTE}>
          Burner
        </span>
      )}
    </div>
    </>
  );
  if (desktop)
    return (
      <div className="relative h-full w-full">
        <DesktopPane paneId={id} active={active && visible} />
        {badges}
      </div>
    );
  if (ftp)
    return (
      <div className="relative h-full w-full">
        <FtpPane paneId={id} active={active && visible} />
        {badges}
      </div>
    );
  return (
    <div className="flex h-full w-full min-w-0">
      <div className="relative min-w-0 flex-1">
        <TerminalPane paneId={id} active={active} visible={visible} dimmed={multi && !tab.zoomed && !active} />
        {badges}
      </div>
      {files && <FilePanel paneId={id} active={active && visible} />}
    </div>
  );
}

function Node({ node, tab, visible, multi }: { node: LayoutNode; tab: TerminalTab; visible: boolean; multi: boolean }) {
  if (node.type === "pane") return <PaneSlot id={node.id} tab={tab} visible={visible} multi={multi} />;
  // Maximized: every Pane stays mounted (its Session keeps running); only the active one shows.
  const shown = (c: LayoutNode) => !tab.zoomed || paneIds(c).includes(tab.activePane);
  return (
    <div className={`flex h-full w-full min-h-0 min-w-0 ${node.dir === "row" ? "flex-row" : "flex-col"}`}>
      {node.children.map((c, i) => (
        <Fragment key={c.id}>
          {i > 0 && !tab.zoomed && <Divider split={node} index={i - 1} />}
          <div className="relative min-h-0 min-w-0" hidden={!shown(c)} style={{ flex: `${tab.zoomed ? 1 : node.sizes[i]} 1 0` }}>
            <Node node={c} tab={tab} visible={visible && shown(c)} multi={multi} />
          </div>
        </Fragment>
      ))}
    </div>
  );
}

export function Workspace({ tab, visible }: { tab: TerminalTab; visible: boolean }) {
  return <Node node={tab.layout} tab={tab} visible={visible} multi={paneIds(tab.layout).length > 1} />;
}
