// The Transfer Queue: a drawer above the status bar. Conflicts are answered here, never in a
// modal that takes focus from the shell.

import { memo, useEffect, useMemo, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { ArrowDownToLine, ArrowUpFromLine, ChevronRight, Pause, Play, RotateCw, X } from "lucide-react";
import { transferAnswer, transferCancel, transferClear, transferItems, transferPause, transferResume, transferRetry, transfersForget, type Resolve, type TransferFile, type TransferView } from "./ipc";
import { formatSize } from "./model";
import { unfinished, useFiles } from "./store";

const btn =
  "grid size-6 shrink-0 place-items-center rounded-[var(--radius-sm)] text-muted-foreground hover:bg-secondary hover:text-foreground focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-[var(--color-focus)]";
const textBtn =
  "h-6 rounded-[var(--radius-sm)] border border-border px-[var(--space-xs)] text-[length:var(--text-xs)] text-foreground hover:bg-secondary focus-visible:outline-2 focus-visible:outline-[var(--color-focus)]";

export function formatEta(s: number | null): string {
  if (s === null) return "";
  if (s < 60) return `${s} s left`;
  if (s < 3600) return `${Math.ceil(s / 60)} min left`;
  return `${Math.floor(s / 3600)} h ${Math.ceil((s % 3600) / 60)} min left`;
}

const stateText = (v: TransferView): string => {
  switch (v.state.kind) {
    case "queued": return "Queued";
    case "running": return v.rate ? `${formatSize(v.rate)}/s · ${formatEta(v.eta)}` : "Starting";
    case "paused": return "Paused";
    case "waiting": return "Waiting for the connection";
    case "conflict": return `${v.state.file} already exists`;
    case "done": return v.note ?? "Done";
    case "cancelled": return "Cancelled";
    case "failed": return v.state.reason;
  }
};

function Conflict({ v }: { v: TransferView }) {
  const [all, setAll] = useState(false);
  const answer = (r: Resolve) => void transferAnswer(v.id, r, all);
  return (
    <div className="flex flex-wrap items-center gap-[var(--space-xs)] pl-[22px]" role="group" aria-label={`${v.state.kind === "conflict" ? v.state.file : v.name} already exists`}>
      <button type="button" className={textBtn} onClick={() => answer("overwrite")}>
        Replace
      </button>
      <button type="button" className={textBtn} onClick={() => answer("keep-both")}>
        Keep both
      </button>
      <button type="button" className={textBtn} onClick={() => answer("skip")}>
        Skip
      </button>
      {v.files > 1 && (
        <label className="flex items-center gap-[var(--space-2xs)] text-[length:var(--text-xs)] text-muted-foreground">
          <input type="checkbox" checked={all} onChange={(e) => setAll(e.target.checked)} className="accent-[var(--color-accent)]" />
          Same for the rest
        </label>
      )}
    </div>
  );
}

function Files({ v }: { v: TransferView }) {
  const [items, setItems] = useState<TransferFile[] | null>(null);
  // Refreshed as the Transfer moves, at the rate its own changes arrive.
  useEffect(() => void transferItems(v.id).then(setItems), [v.id, v.done, v.state.kind]);
  if (!items) return null;
  return (
    <ul className="ml-[22px] max-h-40 overflow-y-auto border-l border-border pl-[var(--space-sm)] text-[length:var(--text-xs)]">
      {items.slice(0, 500).map((f) => (
        <li key={f.name} className="flex gap-[var(--space-sm)] font-mono text-muted-foreground">
          <span className="min-w-0 flex-1 truncate">{f.name}</span>
          <span className="tabular-nums">{f.finished ? "done" : f.size ? `${Math.floor((f.done / f.size) * 100)}%` : ""}</span>
        </li>
      ))}
      {items.length > 500 && <li className="text-muted-foreground">and {items.length - 500} more</li>}
    </ul>
  );
}

type RowProps = { v: TransferView; index: number; count: number; top: number; measure: (el: Element | null) => void };
const Row = memo(function Row({ v, index, count, top, measure }: RowProps) {
  const [open, setOpen] = useState(false);
  const pct = v.total ? Math.min(100, Math.floor((v.done / v.total) * 100)) : v.state.kind === "done" ? 100 : 0;
  const k = v.state.kind;
  const failed = k === "failed";
  const Icon = v.direction === "upload" ? ArrowUpFromLine : ArrowDownToLine;
  return (
    <li ref={measure} data-index={index} aria-setsize={count} aria-posinset={index + 1} style={{ transform: `translateY(${top}px)` }} className="absolute inset-x-0 top-0 grid gap-[var(--space-2xs)] border-b border-border px-[var(--space-sm)] py-[var(--space-xs)]">
      <div className="flex min-w-0 items-center gap-[var(--space-xs)]">
        {v.files > 1 ? (
          <button type="button" aria-expanded={open} aria-label={`${open ? "Hide" : "Show"} the ${v.files} files`} className={`${btn} size-4`} onClick={() => setOpen(!open)}>
            <ChevronRight className={`size-3 transition-transform duration-[var(--dur-micro)] ${open ? "rotate-90" : ""}`} aria-hidden />
          </button>
        ) : (
          <span className="w-4" />
        )}
        <Icon className="size-3.5 shrink-0 text-muted-foreground" aria-hidden />
        <span className="sr-only">{v.direction === "upload" ? "Upload:" : "Download:"}</span>
        <span className="min-w-0 flex-1 truncate text-foreground" title={v.name}>
          {v.name}
          {v.files > 1 && <span className="text-muted-foreground"> · {v.files} files</span>}
        </span>
        <span className="hidden shrink-0 truncate text-[length:var(--text-xs)] text-muted-foreground sm:inline">{v.session}</span>
        <span className="w-24 shrink-0 text-right tabular-nums text-[length:var(--text-xs)] text-muted-foreground">
          {v.total ? `${formatSize(v.done)} / ${formatSize(v.total)}` : ""}
        </span>
        <span className="flex shrink-0 gap-px">
          {(k === "running" || k === "queued" || k === "waiting") && (
            <button type="button" className={btn} aria-label={`Pause ${v.name}`} onClick={() => void transferPause(v.id)}>
              <Pause className="size-3.5" aria-hidden />
            </button>
          )}
          {k === "paused" && (
            <button type="button" className={btn} aria-label={`Resume ${v.name}`} onClick={() => void transferResume(v.id)}>
              <Play className="size-3.5" aria-hidden />
            </button>
          )}
          {(failed || k === "cancelled") && (
            <button type="button" className={btn} aria-label={`Retry ${v.name}`} onClick={() => void transferRetry(v.id)}>
              <RotateCw className="size-3.5" aria-hidden />
            </button>
          )}
          {unfinished(v) && (
            <button type="button" className={btn} aria-label={`Cancel ${v.name}`} onClick={() => void transferCancel(v.id)}>
              <X className="size-3.5" aria-hidden />
            </button>
          )}
        </span>
      </div>
      <div className="flex items-center gap-[var(--space-sm)] pl-[22px]">
        <div
          role="progressbar"
          aria-label={`${v.name} progress`}
          aria-valuenow={pct}
          aria-valuemin={0}
          aria-valuemax={100}
          className="h-1 flex-1 overflow-hidden rounded-[var(--radius-pill)] bg-[var(--color-rule)]"
        >
          <div className={`h-full ${failed ? "bg-[var(--color-error)]" : k === "done" ? "bg-[var(--color-muted)]" : "bg-[var(--color-accent)]"}`} style={{ width: `${pct}%` }} />
        </div>
        <span className={`w-56 shrink-0 truncate text-[length:var(--text-xs)] ${failed ? "text-[var(--color-error)]" : "text-muted-foreground"}`} title={stateText(v)}>
          {stateText(v)}
        </span>
      </div>
      {k === "conflict" && <Conflict v={v} />}
      {v.note && k !== "done" && <p className="pl-[22px] text-[length:var(--text-xs)] text-muted-foreground">{v.note}</p>}
      {open && <Files v={v} />}
    </li>
  );
});

export function TransferDrawer() {
  const open = useFiles((s) => s.drawer);
  const transfers = useFiles((s) => s.transfers);
  const offer = useFiles((s) => s.offer);
  const list = useMemo(() => Object.values(transfers).sort((a, b) => a.id - b.id), [transfers]);
  const finished = list.some((v) => !unfinished(v));
  if (!open) return null;
  return (
    <section aria-label="Transfer Queue" className="absolute inset-x-0 bottom-0 z-30 flex max-h-[45%] min-h-32 flex-col border-t border-border bg-card shadow-[0_-8px_24px_-12px_rgb(0_0_0/0.5)]">
      <header className="flex h-8 shrink-0 items-center gap-[var(--space-sm)] border-b border-border px-[var(--space-sm)]">
        <h2 className="flex-1 font-[family-name:var(--font-body)] text-[length:var(--text-sm)] font-semibold">Transfer Queue</h2>
        {finished && (
          <button type="button" className={textBtn} onClick={() => void transferClear()}>
            Clear finished
          </button>
        )}
        <button type="button" className={btn} aria-label="Close the Transfer Queue" title="Ctrl+Shift+Y" onClick={() => useFiles.getState().setDrawer(false)}>
          <X className="size-3.5" aria-hidden />
        </button>
      </header>
      {offer && (
        <div className="flex flex-wrap items-center gap-[var(--space-sm)] border-b border-border bg-secondary/50 px-[var(--space-sm)] py-[var(--space-xs)]">
          <span className="flex-1">
            {offer.kept.length === 1 ? `“${offer.kept[0]!.name}” was` : `${offer.kept.length} transfers were`} not finished when Terminax closed.
          </span>
          <button type="button" className={textBtn} onClick={() => void useFiles.getState().resumeKept()}>
            Resume
          </button>
          <button
            type="button"
            className={textBtn}
            onClick={() => {
              useFiles.getState().dismissOffer();
              void transfersForget(offer.session);
            }}
          >
            Discard
          </button>
        </div>
      )}
      {list.length === 0 ? (
        <p className="m-auto p-[var(--space-md)] text-muted-foreground">Nothing yet. Drag files onto the File Panel to upload them, or press Ctrl+Shift+S on a remote file to download it.</p>
      ) : (
        <List list={list} />
      )}
    </section>
  );
}

/** Only the rows in view are rendered; each is measured, as expanding one changes its height. */
function List({ list }: { list: TransferView[] }) {
  const scroller = useRef<HTMLDivElement>(null);
  const v = useVirtualizer({ count: list.length, getScrollElement: () => scroller.current, estimateSize: () => 52, overscan: 8, getItemKey: (i) => list[i]!.id });
  return (
    <div ref={scroller} className="min-h-0 flex-1 overflow-y-auto">
      <ul className="relative" style={{ height: v.getTotalSize() }}>
        {v.getVirtualItems().map((it) => (
          <Row key={it.key} measure={v.measureElement} top={it.start} v={list[it.index]!} index={it.index} count={list.length} />
        ))}
      </ul>
    </div>
  );
}

/** The status bar's summary: opens the drawer, and tells screen readers how it goes, politely. */
export function TransferSummary({ className }: { className: string }) {
  const transfers = useFiles((s) => s.transfers);
  const { active, done, total, failed, conflicts } = useMemo(() => {
    const live = Object.values(transfers).filter(unfinished);
    return {
      active: live.length,
      done: live.reduce((n, v) => n + v.done, 0),
      total: live.reduce((n, v) => n + v.total, 0),
      failed: live.filter((v) => v.state.kind === "failed").length,
      conflicts: live.filter((v) => v.state.kind === "conflict").length,
    };
  }, [transfers]);
  if (!Object.keys(transfers).length) return null;
  const pct = total ? Math.floor((done / total) * 100) : 0;
  const text = active ? `${active} ${active === 1 ? "transfer" : "transfers"} · ${pct}%` : "Transfers done";
  // Announced in steps of 10%, not on every tick.
  const spoken = active ? `${active} ${active === 1 ? "transfer" : "transfers"}, ${Math.floor(pct / 10) * 10} percent${conflicts ? `, ${conflicts} need an answer` : ""}${failed ? `, ${failed} failed` : ""}` : "Transfers done";
  return (
    <button type="button" className={`${className} hover:bg-secondary hover:text-foreground focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-[var(--color-focus)]`} onClick={() => useFiles.getState().setDrawer()} aria-label={`${text}. Show the Transfer Queue`}>
      {(conflicts > 0 || failed > 0) && <span aria-hidden className="size-1.5 rounded-full bg-[var(--color-error)]" />}
      <span className="tabular-nums">{text}</span>
      <span className="sr-only" aria-live="polite">
        {spoken}
      </span>
    </button>
  );
}
