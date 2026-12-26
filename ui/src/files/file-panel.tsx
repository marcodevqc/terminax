// The File Panel: the remote side of an SSH Pane, over SFTP on the same connection.

import { useHints } from "@/workspace/shortcuts";
import { EditStrip } from "./edit-strip";
import { editFile } from "./edits";
import { useCallback, useEffect, useId, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { ArrowUp, CircleAlert, Eye, EyeOff, File, FileSymlink, Folder, FolderPlus, LocateFixed, RefreshCw, X } from "lucide-react";
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuSeparator, ContextMenuShortcut, ContextMenuTrigger } from "@/components/ui/context-menu";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { writeClipboard } from "@/lib/clipboard";
import { useStore } from "@/store";
import { getHost, remote } from "@/terminal/host";
import { DeleteDialog, PermissionsDialog } from "./file-dialogs";
import { fsError, pickLocal, sftpChmod, sftpList, sftpMkdir, sftpRemove, sftpRemoveTree, sftpRename, sftpStat, type FsError, type Opened } from "./ipc";
import { breadcrumbs, folderHint, FOLLOW_LINES, formatDate, formatMode, formatSize, joinPath, parentPath, sortEntries, typeahead, visible, type Entry, type FollowShell, type SortKey } from "./model";
import { sftpFor, useFiles } from "./store";

const ROW = 28;
const OVERSCAN = 10;

const iconBtn =
  "grid size-7 shrink-0 place-items-center rounded-[var(--radius-sm)] text-muted-foreground transition-[background-color,color] duration-[var(--dur-micro)] hover:bg-secondary hover:text-foreground focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-[var(--color-focus)] disabled:opacity-45 disabled:pointer-events-none aria-pressed:text-[var(--color-accent)]";
const linkBtn = "text-foreground underline underline-offset-2 hover:text-[var(--color-accent)] focus-visible:outline-2 focus-visible:outline-[var(--color-focus)]";

const validName = (n: string) => n.trim() !== "" && !n.includes("/") && n !== "." && n !== "..";

function IconButton({ label, keys, onClick, disabled, pressed, children }: { label: string; keys?: string; onClick: () => void; disabled?: boolean; pressed?: boolean; children: React.ReactNode }) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <button type="button" aria-label={label} aria-pressed={pressed} className={iconBtn} onClick={onClick} disabled={disabled}>
          {children}
        </button>
      </TooltipTrigger>
      <TooltipContent>
        {label}
        {keys && <span className="ml-[var(--space-xs)] text-muted-foreground">{keys}</span>}
      </TooltipContent>
    </Tooltip>
  );
}

function Message({ title, children }: { title: string; children?: React.ReactNode }) {
  return (
    <div className="grid flex-1 place-content-center gap-[var(--space-xs)] p-[var(--space-lg)] text-center text-muted-foreground">
      <p className="mx-auto text-foreground">{title}</p>
      {children}
    </div>
  );
}

/** The left edge: drag or arrow keys to resize; the width is kept in settings. */
function ResizeHandle({ width, setWidth }: { width: number; setWidth: (w: number, save: boolean) => void }) {
  return (
    <div
      role="separator"
      tabIndex={0}
      aria-orientation="vertical"
      aria-label="Resize the File Panel"
      aria-valuenow={width}
      aria-valuemin={200}
      aria-valuemax={1600}
      className="group relative z-[var(--z-raised)] w-px shrink-0 cursor-col-resize bg-border outline-none"
      onPointerDown={(e) => {
        e.preventDefault();
        const el = e.currentTarget;
        el.setPointerCapture(e.pointerId);
        const x0 = e.clientX;
        const w0 = width;
        let w = w0;
        const move = (ev: PointerEvent) => setWidth((w = Math.min(1600, Math.max(200, w0 + x0 - ev.clientX))), false);
        const up = () => {
          el.removeEventListener("pointermove", move);
          el.removeEventListener("pointerup", up);
          setWidth(w, true);
        };
        el.addEventListener("pointermove", move);
        el.addEventListener("pointerup", up);
      }}
      onKeyDown={(e) => {
        if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
        e.preventDefault();
        const step = e.shiftKey ? 64 : 16;
        setWidth(Math.min(1600, Math.max(200, width + (e.key === "ArrowLeft" ? step : -step))), true);
      }}
    >
      <span aria-hidden className="absolute inset-y-0 -left-[3px] -right-[3px]" />
      <span aria-hidden className="pointer-events-none absolute inset-y-0 -left-px w-[3px] bg-[var(--color-accent)] opacity-0 transition-opacity duration-[var(--dur-micro)] group-hover:opacity-60 group-focus-visible:opacity-100 group-active:opacity-100" />
    </div>
  );
}

/** Offered when the shell does not report its folder: the exact line, typed only on confirm. */
function FollowOffer({ paneId, onClose }: { paneId: string; onClose: () => void }) {
  const [shell, setShell] = useState<FollowShell>("bash");
  const id = useId();
  return (
    <section aria-labelledby={id} className="m-[var(--space-xs)] grid gap-[var(--space-xs)] rounded-[var(--radius-card)] border border-border bg-card p-[var(--space-sm)]">
      <div className="flex items-start gap-[var(--space-xs)]">
        <h3 id={id} className="flex-1 font-[family-name:var(--font-body)] text-[length:var(--text-sm)] font-semibold">
          This shell does not say which folder it is in
        </h3>
        <button type="button" aria-label="Not now" className={`${iconBtn} size-6`} onClick={onClose}>
          <X className="size-3.5" aria-hidden />
        </button>
      </div>
      <p className="text-muted-foreground">To follow it here, Terminax can type this line into the shell. It only changes this login, and it stays out of the shell history.</p>
      <div role="radiogroup" aria-label="Shell" className="flex gap-[var(--space-2xs)]">
        {(["bash", "zsh"] as const).map((s) => (
          <button
            key={s}
            type="button"
            role="radio"
            aria-checked={shell === s}
            onClick={() => setShell(s)}
            className="h-6 rounded-[var(--radius-pill)] border border-border px-[var(--space-sm)] text-[length:var(--text-xs)] text-muted-foreground hover:text-foreground focus-visible:outline-2 focus-visible:outline-[var(--color-focus)] aria-checked:border-[var(--color-accent)] aria-checked:text-foreground"
          >
            {s}
          </button>
        ))}
      </div>
      <code className="block max-h-24 overflow-auto rounded-[var(--radius-sm)] bg-background p-[var(--space-xs)] font-mono text-[length:var(--text-xs)] break-all whitespace-pre-wrap select-text">{FOLLOW_LINES[shell]}</code>
      <div className="flex gap-[var(--space-sm)]">
        <button
          type="button"
          className="h-7 rounded-[var(--radius-sm)] bg-primary px-[var(--space-sm)] text-primary-foreground hover:bg-primary/80 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--color-focus)]"
          onClick={() => {
            getHost(paneId)?.typeLine(FOLLOW_LINES[shell]);
            onClose();
          }}
        >
          Type it into the shell
        </button>
        <button type="button" className={linkBtn} onClick={onClose}>
          Not now
        </button>
      </div>
    </section>
  );
}

/** `path` is fixed when the dialog opens: the panel may move on underneath it. */
type Dialog = { kind: "delete" | "permissions"; entry: Entry; path: string } | null;

/** `full`: the whole Pane, for FTP, which has no terminal beside it. */
export function FilePanel({ paneId, active, full = false }: { paneId: string; active: boolean; full?: boolean }) {
  const session = useStore((s) => s.panes[paneId]?.session ?? null);
  const settled = useStore((s) => s.panes[paneId]?.settled ?? false);
  const exited = useStore((s) => s.panes[paneId]?.exited ?? false);
  const connecting = useStore((s) => s.panes[paneId]?.ssh != null);
  const cwd = useStore((s) => s.panes[paneId]?.cwd ?? null);
  const profile = useStore((s) => s.paneProfiles[paneId]);
  const savedWidth = useStore((s) => s.config.files.panel_width);
  const showHidden = useStore((s) => s.config.files.show_hidden);
  const { updateConfig } = useStore.getState();
  const files = useFiles.getState();

  const [width, setWidthState] = useState(savedWidth);
  const [sftp, setSftp] = useState<Opened | null>(null);
  const [openError, setOpenError] = useState<FsError | null>(null);
  const [path, setPath] = useState<string | null>(null);
  const [entries, setEntries] = useState<Entry[]>([]);
  const [loading, setLoading] = useState(false);
  const [listError, setListError] = useState<FsError | null>(null);
  const [opError, setOpError] = useState<string | null>(null);
  const [report, setReport] = useState<FsError[] | null>(null);
  const [sort, setSort] = useState<{ key: SortKey; dir: "asc" | "desc" }>({ key: "name", dir: "asc" });
  const [selected, setSelected] = useState(0);
  const [follow, setFollow] = useState(true);
  const [typing, setTyping] = useState(false);
  const [renaming, setRenaming] = useState<string | null>(null);
  const hints = useHints();
  const [creating, setCreating] = useState(false);
  const [dialog, setDialog] = useState<Dialog>(null);
  const [offer, setOffer] = useState(false);
  /** Why Permissions is unavailable on this server, once it refused. */
  const [noChmod, setNoChmod] = useState<string | null>(null);
  const [scroll, setScroll] = useState(0);
  const [viewH, setViewH] = useState(400);
  const grid = useRef<HTMLDivElement>(null);
  const gen = useRef(0);
  const keep = useRef<string | null>(null);
  const typed = useRef({ text: "", at: 0 });
  const gridId = useId();

  useEffect(() => setWidthState(savedWidth), [savedWidth]);
  const setWidth = (w: number, save: boolean) => {
    setWidthState(w);
    if (save) updateConfig((c) => void (c.files.panel_width = Math.round(w)));
  };

  // The SFTP Session follows the Pane's Session: a reconnect opens a new one.
  useEffect(() => {
    setSftp(null);
    setOpenError(null);
    if (session === null) return;
    let live = true;
    sftpFor(paneId, session).then(
      (s) => {
        if (!live) return;
        setSftp(s);
        if (s.noChmod) setNoChmod(s.noChmod); // the server said so at login: no need to try first
      },
      (e) => live && setOpenError(fsError(e)),
    );
    return () => void (live = false);
  }, [paneId, session]);

  const rows = useMemo(() => sortEntries(visible(entries, showHidden), sort.key, sort.dir), [entries, showHidden, sort]);

  const load = useCallback(async (id: number, p: string) => {
    const g = ++gen.current;
    setLoading(true);
    setListError(null);
    const acc: Entry[] = [];
    let timer = 0;
    let shown = false;
    const flush = () => {
      timer = 0;
      if (g === gen.current) setEntries([...acc]);
    };
    try {
      await sftpList(id, p, (b) => {
        acc.push(...b);
        // The first batch shows at once; the rest at most every 150 ms, so 50,000 stay smooth.
        if (!shown) (shown = true), flush();
        else if (!timer) timer = window.setTimeout(flush, 150);
      });
      window.clearTimeout(timer);
      flush();
    } catch (e) {
      window.clearTimeout(timer);
      if (g === gen.current) (setEntries([]), setListError(fsError(e)));
    } finally {
      if (g === gen.current) setLoading(false);
    }
  }, []);

  const go = useCallback(
    (p: string, byUser: boolean) => {
      if (!sftp) return;
      if (byUser) setFollow(false);
      keep.current = null;
      setPath(p);
      // Rows of the old folder must never pair with the new path.
      setEntries([]);
      setSelected(0);
      setRenaming(null);
      setCreating(false);
      grid.current?.scrollTo({ top: 0 });
      void load(sftp.id, p);
    },
    [sftp, load],
  );
  const refresh = () => {
    if (!sftp || path === null) return;
    keep.current = rows[selected]?.name ?? null;
    void load(sftp.id, path);
  };

  // Keep the selected name selected across a refresh.
  useEffect(() => {
    if (keep.current === null) return;
    const i = rows.findIndex((r) => r.name === keep.current);
    if (i >= 0) setSelected(i);
  }, [rows]);

  // Start at the shell's folder when it reports one, else at home.
  const hint = folderHint(cwd);
  useEffect(() => {
    if (sftp && path === null) go(useFiles.getState().folder[paneId] ?? hint ?? sftp.home, false);
  }, [sftp, path, hint, go, paneId]);
  useEffect(() => {
    if (path !== null) useFiles.getState().setFolder(paneId, path);
  }, [paneId, path]);
  useEffect(() => {
    if (sftp && follow && hint && hint !== path && !dialog) go(hint, false);
    // Only a new report or turning Follow on moves the panel.
  }, [hint, follow, sftp]);

  // No OSC 7 a moment after login: offer to set it up.
  // No OSC 7 by the first prompt (which is what sends it): offer to set it up.
  useEffect(() => setOffer(!full && session !== null && settled && !profile?.follow), [full, session, settled, profile?.follow]);

  useEffect(() => {
    const el = grid.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setViewH(el.clientHeight));
    ro.observe(el);
    return () => ro.disconnect();
  }, [sftp]);

  const reveal = (i: number) => {
    const el = grid.current;
    if (!el) return;
    if (i * ROW < el.scrollTop) el.scrollTop = i * ROW;
    else if ((i + 1) * ROW > el.scrollTop + el.clientHeight) el.scrollTop = (i + 1) * ROW - el.clientHeight;
  };
  const select = (i: number) => {
    const n = Math.max(0, Math.min(rows.length - 1, i));
    setSelected(n);
    reveal(n);
  };

  const run = async (what: () => Promise<unknown>, then = refresh) => {
    setOpError(null);
    try {
      await what();
      then();
    } catch (e) {
      setOpError(fsError(e).message);
    }
  };

  const current = rows[selected];
  const pathOf = (e: Entry) => joinPath(path ?? "/", e.name);

  const openEntry = async (e: Entry) => {
    if (!sftp) return;
    if (e.kind === "dir") return go(pathOf(e), true);
    if (e.kind === "link") {
      // A link to a folder opens it; a link to a file stays selected.
      const target = await sftpStat(sftp.id, pathOf(e)).catch(() => null);
      if (target?.kind === "dir") go(pathOf(e), true);
    }
  };

  const download = (e: Entry | undefined) => {
    if (e && (e.kind === "file" || e.kind === "dir" || e.kind === "link")) void files.download(paneId, pathOf(e)).catch((err) => setOpError(fsError(err).message));
  };
  const upload = async (folder: boolean) => {
    if (path === null) return;
    const list = await pickLocal(folder);
    if (list.length) await files.upload(paneId, path, list);
  };

  const remove = (e: Entry, at: string) =>
    run(async () => {
      if (!sftp) return;
      if (e.kind === "dir") {
        const left = await sftpRemoveTree(sftp.id, at);
        if (left.length) setReport(left);
      } else await sftpRemove(sftp.id, at, false);
    });
  const ask = (kind: "delete" | "permissions", entry: Entry) => setDialog({ kind, entry, path: pathOf(entry) });

  // Shortcuts that live in the global table reach the panel of the active Pane.
  useEffect(() => {
    if (!active) return;
    const newFolder = () => path !== null && setCreating(true);
    const dl = () => download(current);
    window.addEventListener("terminax:new-folder", newFolder);
    window.addEventListener("terminax:download", dl);
    return () => {
      window.removeEventListener("terminax:new-folder", newFolder);
      window.removeEventListener("terminax:download", dl);
    };
  });

  const onKeyDown = (e: KeyboardEvent) => {
    if (renaming !== null || creating) return;
    const page = Math.max(1, Math.floor(viewH / ROW) - 1);
    switch (e.key) {
      case "ArrowDown": select(selected + 1); break;
      case "ArrowUp": select(selected - 1); break;
      case "PageDown": select(selected + page); break;
      case "PageUp": select(selected - page); break;
      case "Home": select(0); break;
      case "End": select(rows.length - 1); break;
      case "Enter": if (current) void openEntry(current); break;
      case "Backspace": if (path && path !== "/") go(parentPath(path), true); break;
      case "F2": if (current) setRenaming(current.name); break;
      case "Delete": if (current) ask("delete", current); break;
      default: {
        if (e.key.length !== 1 || e.ctrlKey || e.altKey || e.metaKey || !rows.length) return;
        const t = typed.current;
        t.text = e.timeStamp - t.at > 700 ? e.key : t.text + e.key;
        t.at = e.timeStamp;
        const i = typeahead(rows, t.text, selected);
        if (i >= 0) select(i);
        break;
      }
    }
    e.preventDefault();
  };

  const header = (key: SortKey, label: string, cls: string) => (
    <div role="columnheader" aria-sort={sort.key === key ? (sort.dir === "asc" ? "ascending" : "descending") : "none"} className={cls}>
      <button
        type="button"
        className="w-full truncate rounded-[var(--radius-sm)] text-left hover:text-foreground focus-visible:outline-2 focus-visible:outline-[var(--color-focus)]"
        onClick={() => setSort((s) => ({ key, dir: s.key === key && s.dir === "asc" ? "desc" : "asc" }))}
      >
        {label}
        {sort.key === key && <span aria-hidden>{sort.dir === "asc" ? " ↑" : " ↓"}</span>}
      </button>
    </div>
  );

  const cols = "grid grid-cols-[minmax(0,1fr)_5rem] @[26rem]:grid-cols-[minmax(0,1fr)_5rem_9.5rem] @[34rem]:grid-cols-[minmax(0,1fr)_5rem_9.5rem_6.5rem] items-center gap-[var(--space-sm)] px-[var(--space-sm)]";
  const wide = "hidden @[26rem]:block";
  const wider = "hidden @[34rem]:block";

  // FTP has no shell to notice a drop: reconnect once by itself; a failure stays on screen.
  const lost = exited || openError?.kind === "connection-lost" || listError?.kind === "connection-lost";
  useEffect(() => {
    if (full && lost) void remote(paneId)?.connectSsh(true);
  }, [full, lost, paneId]);

  let body: React.ReactNode;
  if (!profile) body = <Message title="Files need an SSH Session">Open a Profile to browse its files here.</Message>;
  else if (lost)
    body = (
      <Message title="The connection was lost">
        <button type="button" className={`${linkBtn} mx-auto`} onClick={() => void remote(paneId)?.connectSsh()}>
          Reconnect
        </button>
      </Message>
    );
  else if (openError) body = <Message title={openError.kind === "no-sftp" ? "This server does not offer SFTP" : "Files could not be opened"}>{openError.kind !== "no-sftp" && <span>{openError.message}</span>}</Message>;
  else if (!sftp) body = <Message title={connecting ? "Waiting for the login…" : "Opening files…"} />;
  else {
    const first = Math.max(0, Math.floor(scroll / ROW) - OVERSCAN);
    const last = Math.min(rows.length, Math.ceil((scroll + viewH) / ROW) + OVERSCAN);
    const hidden = entries.length - rows.length;
    body = (
      <>
        <div role="row" className={`${cols} h-7 shrink-0 border-b border-border text-[length:var(--text-xs)] text-muted-foreground`}>
          {header("name", "Name", "min-w-0")}
          {header("size", "Size", "text-right [&_button]:text-right")}
          {header("modified", "Modified", wide)}
          {header("mode", "Permissions", wider)}
        </div>
        {creating && (
          <NameInput
            label="New folder name"
            initial=""
            onCancel={() => setCreating(false)}
            onDone={(name) => run(() => sftpMkdir(sftp.id, joinPath(path!, name)), () => ((keep.current = name), setCreating(false), refresh()))}
          />
        )}
        <ContextMenu>
          <ContextMenuTrigger asChild>
            <div
              ref={grid}
              id={gridId}
              role="grid"
              tabIndex={0}
              aria-label={`Files in ${path ?? ""}`}
              aria-rowcount={rows.length + 1}
              aria-busy={loading}
              aria-activedescendant={current ? `${gridId}-r${selected}` : undefined}
              data-upload={path ?? undefined}
              data-upload-pane={paneId}
              onKeyDown={onKeyDown}
              onScroll={(e) => {
                // Re-render only when the window of rows moves by a few, not on every pixel.
                const step = (OVERSCAN / 2) * ROW;
                setScroll(Math.floor(e.currentTarget.scrollTop / step) * step);
              }}
              onContextMenu={(e) => {
                const i = (e.target as HTMLElement).closest<HTMLElement>("[data-index]")?.dataset.index;
                if (i !== undefined) setSelected(Number(i));
              }}
              className="relative min-h-0 flex-1 overflow-y-auto outline-none focus-visible:shadow-[inset_0_0_0_2px_var(--color-focus)] data-[upload-over]:bg-secondary/50"
            >
              {listError ? (
                <Message title={listError.kind === "permission-denied" ? "You may not open this folder" : listError.kind === "not-found" ? "This folder does not exist" : "This folder could not be listed"}>
                  <span className="font-mono text-[length:var(--text-xs)] break-all">{listError.message}</span>
                  {path !== "/" && (
                    <button type="button" className={`${linkBtn} mx-auto`} onClick={() => go(parentPath(path ?? "/"), true)}>
                      Go up
                    </button>
                  )}
                </Message>
              ) : !loading && rows.length === 0 ? (
                <Message title="This folder is empty">
                  {hidden > 0 && (
                    <button type="button" className={`${linkBtn} mx-auto`} onClick={() => updateConfig((c) => void (c.files.show_hidden = true))}>
                      Show {hidden} hidden {hidden === 1 ? "item" : "items"}
                    </button>
                  )}
                </Message>
              ) : (
                <div style={{ height: rows.length * ROW }} className="relative">
                  {rows.slice(first, last).map((e, k) => {
                    const i = first + k;
                    const sel = i === selected;
                    return (
                      <div
                        key={e.name}
                        id={`${gridId}-r${i}`}
                        role="row"
                        aria-rowindex={i + 2}
                        aria-selected={sel}
                        data-index={i}
                        data-upload={e.kind === "dir" ? pathOf(e) : undefined}
                        data-upload-pane={e.kind === "dir" ? paneId : undefined}
                        onClick={() => (setSelected(i), grid.current?.focus())}
                        onDoubleClick={() => void openEntry(e)}
                        style={{ transform: `translateY(${i * ROW}px)`, height: ROW }}
                        className={`${cols} absolute inset-x-0 top-0 cursor-default ${sel ? "bg-secondary text-foreground" : "text-muted-foreground hover:bg-secondary/60"} data-[upload-over]:shadow-[inset_0_0_0_1px_var(--color-accent)]`}
                      >
                        <div role="gridcell" className="flex min-w-0 items-center gap-[var(--space-xs)]">
                          {e.kind === "dir" ? <Folder className="size-3.5 shrink-0 text-[var(--color-accent)]" aria-hidden /> : e.kind === "link" ? <FileSymlink className="size-3.5 shrink-0" aria-hidden /> : <File className="size-3.5 shrink-0" aria-hidden />}
                          {renaming === e.name ? (
                            <NameInput
                              label={`New name for ${e.name}`}
                              initial={e.name}
                              inline
                              onCancel={() => (setRenaming(null), grid.current?.focus())}
                              onDone={(name) =>
                                name === e.name
                                  ? (setRenaming(null), grid.current?.focus())
                                  : run(() => sftpRename(sftp.id, pathOf(e), joinPath(path!, name)), () => ((keep.current = name), setRenaming(null), refresh(), grid.current?.focus()))
                              }
                            />
                          ) : (
                            <span className={`truncate ${sel ? "text-foreground" : "text-[var(--color-ink)]"}`} title={e.target ? `${e.name} → ${e.target}` : e.name}>
                              {e.name}
                              {e.target && <span className="text-muted-foreground"> → {e.target}</span>}
                              {e.kind === "dir" && <span className="sr-only">, folder</span>}
                            </span>
                          )}
                        </div>
                        <div role="gridcell" className="text-right tabular-nums text-[length:var(--text-xs)]">
                          {e.kind === "dir" ? "" : formatSize(e.size)}
                        </div>
                        <div role="gridcell" className={`${wide} truncate tabular-nums text-[length:var(--text-xs)]`}>
                          {formatDate(e.modified)}
                        </div>
                        <div role="gridcell" className={`${wider} font-mono text-[length:var(--text-xs)]`}>
                          {formatMode(e.mode, e.kind)}
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          </ContextMenuTrigger>
          <ContextMenuContent className="w-60">
            {current && (
              <>
                {current.kind === "file" && sftp && (
                  <ContextMenuItem onSelect={() => void editFile(paneId, sftp.id, pathOf(current)).catch((err) => setOpError(String(err)))}>Edit in your editor</ContextMenuItem>
                )}
                <ContextMenuItem onSelect={() => download(current)}>
                  Download… <ContextMenuShortcut>{hints["download"]}</ContextMenuShortcut>
                </ContextMenuItem>
                <ContextMenuItem onSelect={() => setRenaming(current.name)}>
                  Rename <ContextMenuShortcut>F2</ContextMenuShortcut>
                </ContextMenuItem>
                {/* Disabled items take no hover or focus, so the reason is written out, not a tooltip. */}
                <ContextMenuItem disabled={noChmod !== null} onSelect={() => ask("permissions", current)} className={noChmod ? "flex-col items-start gap-0" : undefined}>
                  Permissions…
                  {noChmod && <span className="text-xs">{noChmod}</span>}
                </ContextMenuItem>
                <ContextMenuItem onSelect={() => void writeClipboard(pathOf(current))}>Copy path</ContextMenuItem>
                <ContextMenuItem variant="destructive" onSelect={() => ask("delete", current)}>
                  Delete… <ContextMenuShortcut>Delete</ContextMenuShortcut>
                </ContextMenuItem>
                <ContextMenuSeparator />
              </>
            )}
            <ContextMenuItem onSelect={() => setCreating(true)}>
              New folder <ContextMenuShortcut>{hints["new-folder"]}</ContextMenuShortcut>
            </ContextMenuItem>
            <ContextMenuItem onSelect={() => void upload(false)}>Upload files…</ContextMenuItem>
            <ContextMenuItem onSelect={() => void upload(true)}>Upload a folder…</ContextMenuItem>
            <ContextMenuItem onSelect={refresh}>Refresh</ContextMenuItem>
          </ContextMenuContent>
        </ContextMenu>
        <p className="sr-only" aria-live="polite">
          {loading ? "Loading" : listError ? "" : `${rows.length} items`}
        </p>
      </>
    );
  }

  return (
    <>
      {!full && <ResizeHandle width={width} setWidth={setWidth} />}
      <aside
        aria-label="Files"
        className={`@container flex h-full min-w-0 flex-col bg-card text-[length:var(--text-sm)] ${full ? "flex-1" : "shrink-0"}`}
        style={full ? undefined : { width }}
      >
        <div className="flex h-9 shrink-0 items-center gap-[var(--space-2xs)] border-b border-border px-[var(--space-2xs)]">
          <IconButton label="Up one folder" keys="Backspace" onClick={() => path && go(parentPath(path), true)} disabled={!sftp || !path || path === "/"}>
            <ArrowUp className="size-3.5" aria-hidden />
          </IconButton>
          <div className="min-w-0 flex-1">
            {typing || path === null ? (
              <PathInput
                initial={path ?? ""}
                disabled={!sftp}
                onDone={(p) => {
                  setTyping(false);
                  if (p !== null) go(p.startsWith("/") ? p : joinPath(path ?? sftp?.home ?? "/", p), true);
                }}
              />
            ) : (
              <nav aria-label="Folder path" className="flex min-w-0 items-center overflow-hidden" onDoubleClick={() => setTyping(true)}>
                <ol ref={(el) => void (el && (el.scrollLeft = el.scrollWidth))} className="flex min-w-0 items-center overflow-x-auto font-mono text-[length:var(--text-xs)] [scrollbar-width:none] [&::-webkit-scrollbar]:hidden">
                  {breadcrumbs(path).map((c, i, all) => (
                    <li key={c.path} className="flex shrink-0 items-center">
                      {i > 1 && <span aria-hidden className="px-px text-muted-foreground">/</span>}
                      <button
                        type="button"
                        aria-current={i === all.length - 1 ? "location" : undefined}
                        className="rounded-[var(--radius-sm)] px-[3px] py-px text-muted-foreground hover:bg-secondary hover:text-foreground focus-visible:outline-2 focus-visible:outline-[var(--color-focus)] aria-[current]:text-foreground"
                        onClick={() => go(c.path, true)}
                      >
                        {c.name}
                      </button>
                    </li>
                  ))}
                </ol>
                <button type="button" className="sr-only focus:not-sr-only focus:px-[var(--space-xs)]" onClick={() => setTyping(true)}>
                  Type a path
                </button>
              </nav>
            )}
          </div>
          <IconButton
            label={full ? "FTP has no shell to follow" : follow ? "Following the shell" : "Jump to the shell's folder"}
            pressed={!full && follow && !!hint}
            onClick={() => (setFollow(true), hint && hint !== path && go(hint, false))}
            disabled={full || !sftp || !hint}
          >
            <LocateFixed className="size-3.5" aria-hidden />
          </IconButton>
          <IconButton label={showHidden ? "Hide hidden files" : "Show hidden files"} pressed={showHidden} onClick={() => updateConfig((c) => void (c.files.show_hidden = !c.files.show_hidden))}>
            {showHidden ? <Eye className="size-3.5" aria-hidden /> : <EyeOff className="size-3.5" aria-hidden />}
          </IconButton>
          <IconButton label="New folder" keys="Ctrl+Shift+N" onClick={() => setCreating(true)} disabled={!sftp || path === null}>
            <FolderPlus className="size-3.5" aria-hidden />
          </IconButton>
          <IconButton label="Refresh" onClick={refresh} disabled={!sftp || path === null}>
            <RefreshCw className={`size-3.5 ${loading ? "animate-spin" : ""}`} aria-hidden />
          </IconButton>
          <IconButton
            label={full ? "The files are this Tab: close the Tab to disconnect" : "Close the File Panel"}
            keys={full ? undefined : "Ctrl+Shift+J"}
            onClick={() => files.toggle(paneId)}
            disabled={full}
          >
            <X className="size-3.5" aria-hidden />
          </IconButton>
        </div>
        {offer && !hint && profile && sftp && <FollowOffer paneId={paneId} onClose={() => setOffer(false)} />}
        <EditStrip paneId={paneId} />
        {opError && (
          <div role="alert" className="flex items-start gap-[var(--space-xs)] border-b border-border bg-[color-mix(in_oklab,var(--color-error)_12%,transparent)] px-[var(--space-sm)] py-[var(--space-xs)]">
            <CircleAlert className="mt-0.5 size-3.5 shrink-0 text-[var(--color-error)]" aria-hidden />
            <span className="min-w-0 flex-1 break-words">{opError}</span>
            <button type="button" aria-label="Dismiss" className={`${iconBtn} size-5`} onClick={() => setOpError(null)}>
              <X className="size-3" aria-hidden />
            </button>
          </div>
        )}
        {report && (
          <div role="alert" className="grid gap-[var(--space-2xs)] border-b border-border px-[var(--space-sm)] py-[var(--space-xs)]">
            <div className="flex items-center gap-[var(--space-xs)]">
              <CircleAlert className="size-3.5 shrink-0 text-[var(--color-error)]" aria-hidden />
              <span className="flex-1">
                {report.length} {report.length === 1 ? "item was" : "items were"} not removed
              </span>
              <button type="button" aria-label="Dismiss" className={`${iconBtn} size-5`} onClick={() => setReport(null)}>
                <X className="size-3" aria-hidden />
              </button>
            </div>
            <ul className="max-h-28 overflow-y-auto font-mono text-[length:var(--text-xs)] text-muted-foreground">
              {report.slice(0, 200).map((r, i) => (
                <li key={i} className="break-all">
                  {r.message}
                </li>
              ))}
            </ul>
          </div>
        )}
        <div className="flex min-h-0 flex-1 flex-col">{body}</div>
      </aside>
      {sftp && dialog?.kind === "delete" && (
        <DeleteDialog sftp={sftp.id} path={dialog.path} entry={dialog.entry} onClose={() => (setDialog(null), grid.current?.focus())} onConfirm={() => (void remove(dialog.entry, dialog.path), setDialog(null), grid.current?.focus())} />
      )}
      {sftp && dialog?.kind === "permissions" && (
        <PermissionsDialog
          entry={dialog.entry}
          path={dialog.path}
          onClose={() => (setDialog(null), grid.current?.focus())}
          onApply={async (mode) => {
            try {
              await sftpChmod(sftp.id, dialog.path, mode);
            } catch (e) {
              const err = fsError(e);
              // FTP servers may refuse SITE CHMOD outright: say so on the menu item from now on.
              if (err.kind === "other" && /does not let Terminax change permissions/.test(err.message)) setNoChmod(err.message);
              throw new Error(err.message);
            }
            refresh();
          }}
        />
      )}
    </>
  );
}

function NameInput({ label, initial, inline, onDone, onCancel }: { label: string; initial: string; inline?: boolean; onDone: (name: string) => void; onCancel: () => void }) {
  const [v, setV] = useState(initial);
  const bad = v !== "" && !validName(v);
  return (
    <div className={inline ? "min-w-0 flex-1" : "border-b border-border px-[var(--space-sm)] py-[var(--space-2xs)]"}>
      <input
        autoFocus
        aria-label={label}
        aria-invalid={bad}
        value={v}
        spellCheck={false}
        onChange={(e) => setV(e.target.value)}
        onFocus={(e) => {
          // Select the name without its extension, as file managers do.
          const dot = initial.lastIndexOf(".");
          e.currentTarget.setSelectionRange(0, dot > 0 ? dot : initial.length);
        }}
        onKeyDown={(e) => {
          e.stopPropagation();
          if (e.key === "Escape") onCancel();
          else if (e.key === "Enter" && validName(v)) onDone(v);
        }}
        onBlur={onCancel}
        className="h-6 w-full min-w-0 rounded-[var(--radius-sm)] border border-[var(--color-accent)] bg-background px-[var(--space-2xs)] text-foreground outline-none aria-[invalid=true]:border-[var(--color-error)]"
      />
      {bad && <span className="sr-only">A name cannot contain a slash or be . or ..</span>}
    </div>
  );
}

function PathInput({ initial, disabled, onDone }: { initial: string; disabled: boolean; onDone: (p: string | null) => void }) {
  const [v, setV] = useState(initial);
  return (
    <input
      autoFocus={!disabled}
      disabled={disabled}
      aria-label="Folder path"
      value={v}
      spellCheck={false}
      onChange={(e) => setV(e.target.value)}
      onFocus={(e) => e.currentTarget.select()}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "Escape") onDone(null);
        else if (e.key === "Enter" && v.trim()) onDone(v.trim());
      }}
      onBlur={() => onDone(null)}
      className="h-7 w-full rounded-[var(--radius-sm)] border border-border bg-background px-[var(--space-xs)] font-mono text-[length:var(--text-xs)] text-foreground outline-none focus:border-[var(--color-accent)]"
    />
  );
}
