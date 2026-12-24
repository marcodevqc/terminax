// The Server Stats strip under an SSH Pane, and its details (M4-08).

import { useEffect, useRef, useState } from "react";
import { ArrowDown, ArrowUp, TriangleAlert, X } from "lucide-react";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { useStore } from "@/store";
import { fullest, HIGH, percent, push, rate, statsPause, statsResume, statsStart, statsStop, uptime, usedOf, useWindowShown, type Stats, type StatsEvent } from "./stats";

type State =
  | { kind: "waiting" }
  /** Stalled before the first figures. */
  | { kind: "silent" }
  | { kind: "live"; stats: Stats; at: Date; stalled: boolean }
  | { kind: "notLinux" }
  | { kind: "ended" };

type History = { cpu: number[]; rx: number[]; tx: number[] };
const EMPTY: History = { cpu: [], rx: [], tx: [] };

/** Samples while `on`, paused while not `shown`; history resets with the Session. */
function useServerStats(session: number | null, on: boolean, shown: boolean) {
  const [state, setState] = useState<State>({ kind: "waiting" });
  const [history, setHistory] = useState<History>(EMPTY);
  const shownRef = useRef(shown);
  shownRef.current = shown;

  useEffect(() => {
    if (session === null || !on) return;
    setState({ kind: "waiting" });
    setHistory(EMPTY);
    let live = true;
    const onEvent = (e: StatsEvent) => {
      if (!live) return;
      if (e.kind === "stats") {
        const { kind: _, ...stats } = e;
        setState({ kind: "live", stats, at: new Date(), stalled: false });
        setHistory((h) => ({ cpu: push(h.cpu, stats.cpu), rx: push(h.rx, stats.netRx), tx: push(h.tx, stats.netTx) }));
      } else if (e.kind === "stalled") setState((s) => (s.kind === "live" ? { ...s, stalled: true } : { kind: "silent" }));
      else if (e.kind === "notLinux") setState({ kind: "notLinux" });
      else setState({ kind: "ended" });
    };
    void statsStart(session, onEvent)
      .then(() => (shownRef.current ? undefined : statsPause(session)))
      .catch(() => live && setState({ kind: "ended" }));
    return () => {
      live = false;
      void statsStop(session);
    };
  }, [session, on]);

  // Before the loop has started this does nothing; the start above pauses it if hidden by then.
  useEffect(() => {
    if (session === null || !on) return;
    void (shown ? statsResume(session) : statsPause(session));
  }, [shown, session, on]);

  return { state, history };
}

function Spark({ values, max, label }: { values: number[]; max?: number; label: string }) {
  const W = 36;
  const H = 12;
  if (values.length < 2) return <span className="hidden w-9 @[64rem]:inline-block" aria-hidden />;
  const top = Math.max(max ?? 0, ...values, 1);
  const pts = values.map((v, i) => `${((i + (30 - values.length)) / 29) * W},${H - (Math.max(0, v) / top) * (H - 1) - 0.5}`).join(" ");
  return (
    // The span hides it: base.css sets svg { display: block } outside the utility layer.
    <span aria-hidden data-label={label} className="hidden w-9 shrink-0 text-[var(--color-muted)] @[64rem]:inline-block">
      <svg viewBox={`0 0 ${W} ${H}`} className="h-3 w-9 overflow-visible">
        <polyline points={pts} fill="none" stroke="currentColor" strokeWidth="1" strokeLinejoin="round" vectorEffect="non-scaling-stroke" />
      </svg>
    </span>
  );
}

// The error colour alone is too faint for small text on light themes; toward the ink it reads.
const warn = "text-[color-mix(in_oklab,var(--color-error)_40%,var(--color-ink))]";
const seg = "flex shrink-0 items-center gap-[var(--space-2xs)] whitespace-nowrap";
const label = "text-[10px] font-medium uppercase tracking-[0.06em] text-[var(--color-muted)]";

function High({ on }: { on: boolean }) {
  return on ? <TriangleAlert aria-hidden className={`size-3 shrink-0 ${warn}`} /> : null;
}

/** What a screen reader hears when the strip gets focus. */
function summary(s: Stats): string {
  const d = fullest(s.disks);
  const hi = (p: number) => (p >= HIGH ? " (high)" : "");
  const mem = percent(s.mem.used, s.mem.total);
  return [
    `CPU ${Math.round(s.cpu)}%${hi(s.cpu)}`,
    `memory ${usedOf(s.mem.used, s.mem.total)}${hi(mem)}`,
    `load ${s.load[0].toFixed(2)}`,
    `down ${rate(s.netRx)}, up ${rate(s.netTx)}`,
    d ? `disk ${d.mount} ${Math.round(percent(d.used, d.size))}% used${hi(percent(d.used, d.size))}${s.disksStale ? " (not updated)" : ""}` : null,
  ]
    .filter(Boolean)
    .join(", ");
}

function Bar({ value, className = "" }: { value: number; className?: string }) {
  return (
    <span aria-hidden className={`relative block h-1.5 overflow-hidden rounded-full bg-[var(--color-paper-3)] ${className}`}>
      <span className={`absolute inset-y-0 left-0 rounded-full ${value >= HIGH ? "bg-[var(--color-error)]" : "bg-[var(--color-ink)]/60"}`} style={{ width: `${Math.max(0, Math.min(100, value))}%` }} />
    </span>
  );
}

function Section({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <section className="flex flex-col gap-[var(--space-2xs)]">
      <h3 className={label}>{title}</h3>
      {children}
    </section>
  );
}

function Details({ s, at, stalled }: { s: Stats; at: Date; stalled: boolean }) {
  const row = "grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-[var(--space-sm)]";
  return (
    <div className="flex shrink-0 flex-col gap-[var(--space-sm)] text-xs tabular-nums">
      <Section title={`CPU · ${s.cores.length} ${s.cores.length === 1 ? "core" : "cores"}`}>
        <div className={row}>
          <Bar value={s.cpu} />
          <span className="font-mono">{Math.round(s.cpu)}%</span>
        </div>
        {s.cores.length > 1 && (
          <ul aria-label="Each core" className="grid grid-cols-[repeat(auto-fill,minmax(14px,1fr))] gap-[2px]">
            {s.cores.map((c, i) => (
              <li key={i} title={`Core ${i}: ${Math.round(c)}%`} aria-label={`Core ${i}: ${Math.round(c)}%`} className="relative h-4 overflow-hidden rounded-[2px] bg-[var(--color-paper-3)]">
                <span className={`absolute inset-x-0 bottom-0 ${c >= HIGH ? "bg-[var(--color-error)]" : "bg-[var(--color-ink)]/55"}`} style={{ height: `${Math.min(100, c)}%` }} />
              </li>
            ))}
          </ul>
        )}
      </Section>

      <Section title="Memory">
        <div className={row}>
          <Bar value={percent(s.mem.used, s.mem.total)} />
          <span className="font-mono">{usedOf(s.mem.used, s.mem.total)}</span>
        </div>
        {s.swap.total > 0 && (
          <div className={row}>
            <span className="flex items-center gap-[var(--space-xs)]">
              <span className="text-muted-foreground">Swap</span>
              <Bar value={percent(s.swap.used, s.swap.total)} className="flex-1" />
            </span>
            <span className="font-mono">{usedOf(s.swap.used, s.swap.total)}</span>
          </div>
        )}
      </Section>

      <Section title="Load and uptime">
        <p className="font-mono">
          {s.load.map((l) => l.toFixed(2)).join("  ")} <span className="text-muted-foreground">(1, 5, 15 min)</span> · up {uptime(s.uptime)}
        </p>
      </Section>

      {s.ifaces.length > 0 && (
        <Section title="Network">
          <ul className="grid grid-cols-[minmax(0,1fr)_auto_auto] gap-x-[var(--space-sm)] font-mono">
            {s.ifaces.map((i) => (
              <li key={i.name} className="col-span-3 grid grid-cols-subgrid" aria-label={`${i.name}: down ${rate(i.rx)}, up ${rate(i.tx)}`}>
                <span className="truncate" title={i.name}>
                  {i.name}
                </span>
                <span className="text-right">↓ {rate(i.rx)}</span>
                <span className="text-right">↑ {rate(i.tx)}</span>
              </li>
            ))}
          </ul>
        </Section>
      )}

      {s.disks.length > 0 && (
        <Section title="Disks">
          {s.disksStale && (
            <p className="text-[var(--color-ink)]">Not updated: the disk check has not answered for 30 seconds, often a network mount that hangs. These are its last figures.</p>
          )}
          <ul className={`flex flex-col gap-[var(--space-xs)] ${s.disksStale ? "[&_.font-mono]:text-muted-foreground" : ""}`}>
            {s.disks.map((d) => (
              <li key={d.mount} className="flex flex-col gap-[2px]">
                <div className={row}>
                  <span className="truncate font-mono" title={d.mount}>
                    {d.mount}
                  </span>
                  <span className="font-mono">{usedOf(d.used, d.size)}</span>
                </div>
                <Bar value={percent(d.used, d.size)} />
              </li>
            ))}
          </ul>
        </Section>
      )}
      <p className="text-muted-foreground">
        {stalled ? "No data for 10 seconds; last sample" : "Last sample"} {at.toLocaleTimeString()}
      </p>
    </div>
  );
}

export function StatsStrip({ paneId, visible }: { paneId: string; visible: boolean }) {
  const session = useStore((s) => s.panes[paneId]?.session ?? null);
  const host = useStore((s) => s.paneProfiles[paneId]?.host ?? "");
  const windowShown = useWindowShown();
  const [closed, setClosed] = useState(false);
  const [open, setOpen] = useState(false);
  const { state, history } = useServerStats(session, !closed, visible && windowShown);
  if (closed || session === null) return null;

  const close = (
    <button
      type="button"
      aria-label="Close Server Stats for this Pane"
      title="Close Server Stats for this Pane"
      className="grid size-[var(--h-statusbar)] shrink-0 place-items-center text-[var(--color-muted)] hover:text-foreground focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-[var(--color-focus)]"
      onClick={() => setClosed(true)}
    >
      <X className="size-3" aria-hidden />
    </button>
  );
  const shell = (body: React.ReactNode) => (
    <div role="group" aria-label="Server Stats" className="@container flex h-[var(--h-statusbar)] shrink-0 items-stretch border-t border-border bg-card text-xs text-muted-foreground">
      {body}
      {close}
    </div>
  );

  if (state.kind !== "live") {
    const text = state.kind === "waiting" ? "Server Stats: reading…" : state.kind === "silent" ? "Server Stats: no data from the server for 10 seconds." : state.kind === "notLinux" ? "Server Stats need a Linux server." : "Server Stats stopped: the server ended them.";
    return shell(<p className="flex min-w-0 flex-1 items-center truncate px-[var(--space-sm)]">{text}</p>);
  }

  const s = state.stats;
  const mem = percent(s.mem.used, s.mem.total);
  const disk = fullest(s.disks);
  const diskPct = disk ? percent(disk.used, disk.size) : 0;
  const peak = Math.max(...history.rx, ...history.tx, 1);
  return shell(
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button
          type="button"
          aria-label={`Server Stats: ${summary(s)}${state.stalled ? ". No data for 10 seconds" : ""}. Show details`}
          className={`flex min-w-0 flex-1 items-center gap-[var(--space-md)] overflow-hidden px-[var(--space-sm)] text-left font-mono tabular-nums hover:bg-[var(--color-paper-3)] focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-[var(--color-focus)] ${state.stalled ? "[&_.text-foreground]:text-muted-foreground" : ""}`}
        >
          <span className={seg}>
            <span className={label}>CPU</span>
            <High on={s.cpu >= HIGH} />
            <span className={`w-[4ch] text-right ${s.cpu >= HIGH ? warn : "text-foreground"}`}>{Math.round(s.cpu)}%</span>
            <Spark values={history.cpu} max={100} label="CPU" />
          </span>
          <span className={seg}>
            <span className={label}>Mem</span>
            <High on={mem >= HIGH} />
            <span className={mem >= HIGH ? warn : "text-foreground"}>{usedOf(s.mem.used, s.mem.total)}</span>
          </span>
          <span className={`${seg} hidden @[34rem]:flex`}>
            <span className={label}>Load</span>
            <span className="text-foreground">{s.load[0].toFixed(2)}</span>
          </span>
          {/* Whole segments drop out as the Pane narrows (sparklines first): never half of one. */}
          <span className={`${seg} hidden @[22rem]:flex`}>
            <ArrowDown aria-hidden className="size-3 text-[var(--color-muted)]" />
            <span className="min-w-[9ch] text-foreground">{rate(s.netRx)}</span>
            <Spark values={history.rx} max={peak} label="Down" />
          </span>
          <span className={`${seg} hidden @[28rem]:flex`}>
            <ArrowUp aria-hidden className="size-3 text-[var(--color-muted)]" />
            <span className="min-w-[9ch] text-foreground">{rate(s.netTx)}</span>
            <Spark values={history.tx} max={peak} label="Up" />
          </span>
          {disk && (
            <span className={`${seg} hidden min-w-0 shrink @[52rem]:flex`}>
              <span className={label}>Disk</span>
              <span className="min-w-0 max-w-[16ch] truncate" title={disk.mount}>
                {disk.mount}
              </span>
              <High on={diskPct >= HIGH} />
              <span className={s.disksStale ? "text-muted-foreground" : diskPct >= HIGH ? warn : "text-foreground"}>{usedOf(disk.used, disk.size)}</span>
              {s.disksStale && <span className="font-sans text-[var(--color-ink)]">not updated</span>}
            </span>
          )}
          {state.stalled && <span className={`${seg} font-sans text-[var(--color-ink)]`}>no data for 10 s</span>}
        </button>
      </PopoverTrigger>
      <PopoverContent side="top" align="start" aria-labelledby={`stats-${paneId}`} className="max-h-[min(70vh,34rem)] w-[min(24rem,calc(100vw-2rem))] overflow-y-auto">
        <h2 id={`stats-${paneId}`} className="shrink-0 truncate font-heading text-sm text-foreground">
          Server Stats <span className="font-mono text-xs text-muted-foreground">{host}</span>
        </h2>
        <Details s={s} at={state.at} stalled={state.stalled} />
      </PopoverContent>
    </Popover>,
  );
}
