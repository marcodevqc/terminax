import { memo, useDeferredValue, useEffect, useMemo, useRef, useState, type KeyboardEvent, type MouseEvent, type ReactNode, type RefObject } from "react";
import { BulkEdit } from "./bulk-edit";
import { ChevronRight, Import, Plus, Search, SquareTerminal } from "lucide-react";
import { Button } from "@/components/ui/button";
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuSeparator, ContextMenuShortcut, ContextMenuTrigger } from "@/components/ui/context-menu";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { pointerDrag } from "@/lib/pointer-drag";
import { useStore } from "@/store";
import { UnlockForm } from "@/vault/vault-view";
import { allTags, blank, buildTree, duplicate, isFtp, moveToFolder, protocolTag, routeChoice, toForm, type Profile, type ProfileForm } from "./model";
import { DeleteDialog, ProfileDialog } from "./profile-dialog";

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

type Item =
  | { key: string; kind: "local"; level: 1 }
  | { key: string; kind: "folder"; level: 1; name: string; count: number; expanded: boolean }
  | { key: string; kind: "profile"; level: 1 | 2; profile: Profile; parent: string | null };

const rowBase =
  "flex h-7 items-center gap-[var(--space-xs)] rounded-[var(--radius-sm)] pr-[var(--space-xs)] text-muted-foreground transition-[background-color,color] duration-[var(--dur-micro)] hover:bg-secondary hover:text-foreground";
// The treeitem takes focus; its own row shows it, never the rows nested inside it.
const itemFocus = "outline-none [&:focus-visible>div]:outline-2 [&:focus-visible>div]:outline-offset-[-2px] [&:focus-visible>div]:outline-[var(--color-focus)] [&[aria-selected=true]>div]:bg-secondary [&[aria-selected=true]>div]:text-foreground";

function ProfileRow({ p }: { p: Profile }) {
  return (
    <>
      <span aria-hidden className="size-2 shrink-0 rounded-full" style={{ background: p.color ?? "transparent", boxShadow: p.color ? undefined : "inset 0 0 0 1px var(--color-rule)" }} />
      <span className="min-w-0 shrink-0 truncate text-foreground [max-width:60%]">{p.name}</span>
      <span className="min-w-0 flex-1 truncate font-mono text-[length:var(--text-xs)]">{p.host}</span>
      {p.protocol && p.protocol !== "ssh" && <span className="shrink-0 font-mono text-[length:var(--text-xs)] uppercase tracking-wide">{protocolTag(p.protocol)}</span>}
      {routeChoice(p.route) !== "direct" && (
        <span className="shrink-0 font-mono text-[length:var(--text-xs)] uppercase tracking-wide" title={routeChoice(p.route) === "socks5" ? "Through a SOCKS5 proxy" : "Through Tor"}>
          {routeChoice(p.route) === "socks5" ? "proxy" : "tor"}
        </span>
      )}
    </>
  );
}

type Actions = {
  focus: (key: string) => void;
  open: (i: Item, split: boolean) => void;
  toggle: (name: string) => void;
  setFocusKey: (key: string) => void;
  /** Drag a Profile to a folder row, or to the empty list for no folder. */
  drag: (id: string, e: React.PointerEvent) => void;
  filtering: boolean;
  click: (i: Item, e: React.MouseEvent) => void;
};

type RowProps = { i: Item; setSize: number; pos: number; selected: boolean; picked?: boolean; act: RefObject<Actions>; children?: ReactNode };

const Row = memo(function Row({ i, setSize, pos, selected, picked, act, children }: RowProps) {
  const a = () => act.current;
  const common = {
    "data-key": i.key,
    role: "treeitem",
    "aria-level": i.level,
    "aria-setsize": setSize,
    "aria-posinset": pos,
    // With Profiles picked for bulk edit (M6-08), selection is the pick; otherwise the focus.
    "aria-selected": picked ?? selected,
    tabIndex: selected ? 0 : -1,
    onFocus: (e: React.FocusEvent) => e.target === e.currentTarget && a().setFocusKey(i.key),
    className: itemFocus,
  } as const;
  const indent = { paddingLeft: `calc(var(--space-xs) + ${(i.level - 1) * 16}px)` };

  if (i.kind === "local")
    return (
      <li {...common} onDoubleClick={() => a().open(i, false)} onClick={() => a().focus(i.key)}>
        <div className={rowBase} style={indent}>
          <SquareTerminal className="size-3.5 shrink-0" aria-hidden />
          <span className="text-foreground">Local shell</span>
        </div>
      </li>
    );

  if (i.kind === "folder")
    return (
      <li {...common} aria-expanded={i.expanded} data-drop={i.name}>
        <div
          className={`${rowBase} [[data-drop-over]>&]:bg-secondary [[data-drop-over]>&]:shadow-[inset_0_0_0_1px_var(--color-accent)]`}
          style={indent}
          onClick={() => (a().focus(i.key), !a().filtering && a().toggle(i.name))}
        >
          <ChevronRight className={`size-3.5 shrink-0 transition-transform duration-[var(--dur-micro)] ${i.expanded ? "rotate-90" : ""}`} aria-hidden />
          <span className="min-w-0 flex-1 truncate font-medium text-foreground">{i.name}</span>
          <span className="tabular-nums text-[length:var(--text-xs)]">{i.count}</span>
        </div>
        {children}
      </li>
    );

  const p = i.profile;
  return (
    <li
      {...common}
      onPointerDown={(e) => {
        e.stopPropagation();
        a().drag(p.id, e);
      }}
      onClick={(e) => a().click(i, e)}
      onDoubleClick={(e) => !e.shiftKey && a().open(i, e.ctrlKey || e.metaKey)}
      title={`${p.protocol && p.protocol !== "ssh" ? `${protocolTag(p.protocol)}://` : ""}${p.user ? `${p.user}@` : ""}${p.host}:${p.port}`}
    >
      <div className={rowBase} style={{ paddingLeft: `calc(var(--space-xs) + ${(i.level - 1) * 16 + (i.level === 2 ? 6 : 0)}px)` }}>
        <ProfileRow p={p} />
      </div>
    </li>
  );
});

function Tree({ profiles }: { profiles: Profile[] }) {
  const [query, setQuery] = useState("");
  const [tag, setTag] = useState<string | null>(null);
  const [collapsed, setCollapsed] = useState<Set<string>>(() => new Set());
  const [focusKey, setFocusKey] = useState("local");
  const [dialog, setDialog] = useState<{ mode: "new" | "edit"; form: ProfileForm } | null>(null);
  const [deleting, setDeleting] = useState<Profile | null>(null);
  const [menu, setMenu] = useState<Item | null>(null);
  const [error, setError] = useState<string | null>(null);
  // Profiles picked with Ctrl/Shift+click or Space, for editing many at once (M6-08).
  const [picked, setPicked] = useState<Set<string>>(() => new Set());
  const [anchor, setAnchor] = useState<string | null>(null);
  const [bulk, setBulk] = useState<Profile[] | null>(null);
  const treeRef = useRef<HTMLUListElement>(null);
  const { openProfile, saveProfile } = useStore.getState();

  // "Show this folder" after an import: open it, clear filters that would hide it, focus it.
  const reveal = useStore((s) => s.reveal);
  useEffect(() => {
    if (reveal === null) return;
    setQuery("");
    setTag(null);
    setCollapsed((c) => {
      const n = new Set(c);
      n.delete(reveal);
      return n;
    });
    setFocusKey(`f:${reveal}`);
    requestAnimationFrame(() => treeRef.current?.querySelector<HTMLElement>(`[data-key="${CSS.escape(`f:${reveal}`)}"]`)?.focus());
    useStore.getState().revealFolder(null);
  }, [reveal]);

  const deferredQuery = useDeferredValue(query);
  const tree = useMemo(() => buildTree(profiles, deferredQuery, tag), [profiles, deferredQuery, tag]);
  const tags = useMemo(() => allTags(profiles), [profiles]);
  const filtering = query.trim() !== "" || tag !== null;

  // Items keep their identity while unchanged, so memoized rows skip re-rendering.
  const cache = useRef(new Map<string, Item>());
  const items = useMemo(() => {
    const prev = cache.current;
    const next = new Map<string, Item>();
    const keep = (it: Item) => {
      const old = prev.get(it.key);
      const same = old && (Object.keys(it) as (keyof Item)[]).every((k) => old[k] === it[k]);
      const v = same ? old : it;
      next.set(it.key, v);
      return v;
    };
    const out: Item[] = [keep({ key: "local", kind: "local", level: 1 })];
    for (const f of tree.folders) {
      const key = `f:${f.name}`;
      const expanded = filtering || !collapsed.has(f.name);
      out.push(keep({ key, kind: "folder", level: 1, name: f.name, count: f.profiles.length, expanded }));
      if (expanded) for (const p of f.profiles) out.push(keep({ key: `p:${p.id}`, kind: "profile", level: 2, profile: p, parent: key }));
    }
    for (const p of tree.loose) out.push(keep({ key: `p:${p.id}`, kind: "profile", level: 1, profile: p, parent: null }));
    cache.current = next;
    return out;
  }, [tree, collapsed, filtering]);

  const current = items.find((i) => i.key === focusKey) ?? items[0]!;

  const focus = (key: string) => {
    setFocusKey(key);
    requestAnimationFrame(() => treeRef.current?.querySelector<HTMLElement>(`[data-key="${CSS.escape(key)}"]`)?.focus());
  };

  const toggle = (name: string, open?: boolean) =>
    setCollapsed((c) => {
      const n = new Set(c);
      if (open ?? n.has(name)) n.delete(name);
      else n.add(name);
      return n;
    });

  const run = (fn: () => Promise<void>) => fn().catch((e) => setError(message(e)));

  const open = (i: Item, split: boolean) => {
    if (i.kind === "local") openProfile(null, split);
    else if (i.kind === "profile") openProfile(i.profile.id, split);
    else toggle(i.name);
  };
  const edit = (p: Profile) => setDialog({ mode: "edit", form: toForm(p) });
  const create = (folder = "") => setDialog({ mode: "new", form: blank(folder) });
  const folderOf = (i: Item) => (i.kind === "folder" ? i.name : i.kind === "profile" ? i.profile.folder : "");
  const move = (id: string, folder: string) => {
    const p = profiles.find((x) => x.id === id);
    if (p && p.folder !== folder) void run(() => saveProfile(moveToFolder(p, folder)));
  };

  const togglePick = (id: string) =>
    setPicked((s) => {
      const n = new Set(s);
      if (!n.delete(id)) n.add(id);
      return n;
    });
  const click = (i: Item, e: React.MouseEvent) => {
    focus(i.key);
    if (i.kind !== "profile") return;
    const id = i.profile.id;
    if (e.shiftKey && anchor) {
      const shownIds = items.flatMap((x) => (x.kind === "profile" ? [x.profile.id] : []));
      const [a, b] = [shownIds.indexOf(anchor), shownIds.indexOf(id)].sort((x, y) => x - y);
      if (a! >= 0) setPicked(new Set(shownIds.slice(a, b! + 1)));
    } else if (e.ctrlKey || e.metaKey) {
      togglePick(id);
      setAnchor(id);
    } else {
      if (picked.size) setPicked(new Set());
      setAnchor(id);
    }
  };
  const pickedProfiles = profiles.filter((p) => picked.has(p.id));

  const onKeyDown = (e: KeyboardEvent) => {
    const i = items.indexOf(current);
    const ctrl = e.ctrlKey || e.metaKey;
    let next: Item | undefined;
    switch (e.key) {
      case "ArrowDown": next = items[i + 1]; break;
      case "ArrowUp": next = items[i - 1]; break;
      case "Home": next = items[0]; break;
      case "End": next = items[items.length - 1]; break;
      case "ArrowRight":
        if (current.kind === "folder") {
          if (!current.expanded) toggle(current.name, true);
          else next = items[i + 1];
        }
        break;
      case "ArrowLeft":
        if (current.kind === "folder" && current.expanded && !filtering) toggle(current.name, false);
        else if (current.kind === "profile" && current.parent) next = items.find((x) => x.key === current.parent);
        break;
      case "Enter": open(current, ctrl); break;
      case " ": if (current.kind === "profile") (togglePick(current.profile.id), setAnchor(current.profile.id)); break;
      case "Escape": if (!picked.size) return; setPicked(new Set()); break;
      case "F2": if (current.kind === "profile") edit(current.profile); break;
      case "Delete": if (current.kind === "profile") setDeleting(current.profile); break;
      case "d":
        if (!ctrl || current.kind !== "profile") return;
        void run(() => saveProfile(duplicate(current.profile)));
        break;
      default:
        return;
    }
    e.preventDefault();
    if (next) focus(next.key);
  };

  const fromEvent = (e: MouseEvent) => {
    const key = (e.target as HTMLElement).closest<HTMLElement>("[data-key]")?.dataset.key;
    return items.find((x) => x.key === key) ?? null;
  };

  const drag = (id: string, e: React.PointerEvent) => pointerDrag(e, (folder) => move(id, folder));

  // Rows are memoized and reach these through a ref, so a keystroke in the filter re-renders
  // only the rows whose props changed (500 Profiles must filter within a frame).
  const act = useRef<Actions>(null!);
  act.current = { focus, open, toggle, setFocusKey, drag, filtering, click };
  const row = (i: Item, setSize: number, pos: number, children?: React.ReactNode) => (
    <Row key={i.key} i={i} setSize={setSize} pos={pos} selected={i.key === current.key} picked={picked.size ? i.kind === "profile" && picked.has(i.profile.id) : undefined} act={act}>
      {children}
    </Row>
  );

  const topLevel = 1 + tree.folders.length + tree.loose.length;
  const empty = profiles.length === 0;
  const noMatch = !empty && tree.folders.length === 0 && tree.loose.length === 0;

  return (
    <>
      <Header onNew={() => create(folderOf(current))} />
      <div className="grid gap-[var(--space-xs)] px-[var(--space-sm)] pb-[var(--space-xs)]">
        <div className="relative">
          <Search className="pointer-events-none absolute top-1/2 left-2 size-3.5 -translate-y-1/2 text-muted-foreground" aria-hidden />
          <input
            type="search"
            aria-label="Filter Profiles"
            aria-controls="profile-tree"
            placeholder="Filter"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape" && query) (e.preventDefault(), setQuery(""));
              else if (e.key === "ArrowDown") (e.preventDefault(), focus(items[1]?.key ?? "local"));
              else if (e.key === "Enter") {
                const first = items.find((x) => x.kind === "profile");
                if (first) open(first, e.ctrlKey || e.metaKey);
              }
            }}
            className="h-7 w-full rounded-[var(--radius-sm)] border border-input bg-background pr-2 pl-7 text-foreground outline-none placeholder:text-muted-foreground focus-visible:outline-2 focus-visible:outline-offset-[-1px] focus-visible:outline-[var(--color-focus)] [&::-webkit-search-cancel-button]:hidden"
          />
        </div>
        {tags.length > 0 && (
          <div role="group" aria-label="Filter by tag" className="flex flex-wrap gap-[var(--space-3xs)]">
            {tags.map((t) => (
              <button
                key={t}
                type="button"
                aria-pressed={tag === t}
                onClick={() => setTag(tag === t ? null : t)}
                className="h-5 rounded-[var(--radius-pill)] border border-border px-[var(--space-xs)] text-[length:var(--text-xs)] text-muted-foreground transition-[background-color,color,border-color] duration-[var(--dur-micro)] hover:text-foreground focus-visible:outline-2 focus-visible:outline-[var(--color-focus)] aria-pressed:border-[var(--color-accent)] aria-pressed:text-foreground"
              >
                {t}
              </button>
            ))}
          </div>
        )}
      </div>

      {picked.size > 0 && (
        <div className="mx-[var(--space-sm)] mb-[var(--space-2xs)] flex items-center gap-[var(--space-2xs)] rounded-[var(--radius-sm)] border border-[var(--color-accent)] px-[var(--space-xs)] py-[var(--space-3xs)]">
          <span className="flex-1 text-foreground" aria-live="polite">
            {picked.size} selected
          </span>
          <Button size="sm" variant="ghost" className="h-6 px-2" disabled={pickedProfiles.length < 2} onClick={() => setBulk(pickedProfiles)}>
            Edit…
          </Button>
          <Button size="sm" variant="ghost" className="h-6 px-2" onClick={() => setPicked(new Set())}>
            Clear
          </Button>
        </div>
      )}
      <ContextMenu onOpenChange={(o) => !o && setMenu(null)}>
        <ContextMenuTrigger asChild>
          <div
            className={`min-h-0 flex-1 overflow-x-hidden overflow-y-auto px-[var(--space-2xs)] pb-[var(--space-sm)] data-[drop-over]:bg-secondary/50`}
            data-drop=""
            onContextMenu={(e) => {
              const i = fromEvent(e);
              setMenu(i);
              if (i) setFocusKey(i.key);
            }}
          >
            <ul ref={treeRef} id="profile-tree" role="tree" aria-label="Profiles" aria-multiselectable={picked.size > 0 || undefined} onKeyDown={onKeyDown} className="grid grid-cols-1">
              {items
                .filter((i) => i.level === 1)
                .map((i, n) => {
                  const kids = i.kind === "folder" && i.expanded ? items.filter((c) => c.kind === "profile" && c.parent === i.key) : [];
                  return row(
                    i,
                    topLevel,
                    n + 1,
                    i.kind === "folder" && kids.length > 0 && (
                      <ul role="group" className="grid grid-cols-1">
                        {kids.map((c, k) => row(c, kids.length, k + 1))}
                      </ul>
                    ),
                  );
                })}
            </ul>
            {empty && (
              <div className="grid gap-[var(--space-xs)] px-[var(--space-xs)] pt-[var(--space-md)]">
                <p className="text-muted-foreground">No Profiles yet. A Profile remembers a host, a user and how you log in.</p>
                <div className="flex flex-wrap gap-[var(--space-2xs)]">
                  <Button size="sm" variant="outline" onClick={() => create()}>
                    <Plus aria-hidden /> New Profile
                  </Button>
                  <Button size="sm" variant="ghost" onClick={() => useStore.getState().setImporting(true)}>
                    <Import aria-hidden /> Import…
                  </Button>
                </div>
              </div>
            )}
            {noMatch && <p className="px-[var(--space-xs)] pt-[var(--space-sm)] text-muted-foreground" role="status">Nothing matches “{query || tag}”.</p>}
          </div>
        </ContextMenuTrigger>
        <ContextMenuContent className="w-56">
          {menu?.kind === "profile" ? (
            <>
              <ContextMenuItem onSelect={() => open(menu, false)}>Open <ContextMenuShortcut>Enter</ContextMenuShortcut></ContextMenuItem>
              <ContextMenuItem onSelect={() => open(menu, true)}>Open in split <ContextMenuShortcut>Ctrl+Enter</ContextMenuShortcut></ContextMenuItem>
              {!isFtp(menu.profile.protocol ?? "ssh") && menu.profile.route?.kind !== "tor" && (
                <ContextMenuItem onSelect={() => openProfile(menu.profile.id, false, { torOnce: true })}>Open through Tor</ContextMenuItem>
              )}
              <ContextMenuItem onSelect={() => openProfile(menu.profile.id, false, { burner: true })}>Open as Burner</ContextMenuItem>
              <ContextMenuSeparator />
              {picked.size > 1 && picked.has(menu.profile.id) && <ContextMenuItem onSelect={() => setBulk(pickedProfiles)}>Edit {picked.size} Profiles…</ContextMenuItem>}
              <ContextMenuItem onSelect={() => edit(menu.profile)}>Edit <ContextMenuShortcut>F2</ContextMenuShortcut></ContextMenuItem>
              <ContextMenuItem onSelect={() => void run(() => saveProfile(duplicate(menu.profile)))}>Duplicate <ContextMenuShortcut>Ctrl+D</ContextMenuShortcut></ContextMenuItem>
              <ContextMenuItem variant="destructive" onSelect={() => setDeleting(menu.profile)}>Delete <ContextMenuShortcut>Del</ContextMenuShortcut></ContextMenuItem>
            </>
          ) : menu?.kind === "local" ? (
            <>
              <ContextMenuItem onSelect={() => open(menu, false)}>Open <ContextMenuShortcut>Enter</ContextMenuShortcut></ContextMenuItem>
              <ContextMenuItem onSelect={() => open(menu, true)}>Open in split <ContextMenuShortcut>Ctrl+Enter</ContextMenuShortcut></ContextMenuItem>
            </>
          ) : (
            <>
              <ContextMenuItem onSelect={() => create(menu ? folderOf(menu) : "")}>
                New Profile{menu?.kind === "folder" ? ` in ${menu.name}` : ""}
              </ContextMenuItem>
              <ContextMenuItem onSelect={() => useStore.getState().setImporting(true)}>Import Profiles…</ContextMenuItem>
            </>
          )}
        </ContextMenuContent>
      </ContextMenu>

      {error && (
        <p role="alert" className="border-t border-border px-[var(--space-sm)] py-[var(--space-xs)] text-[var(--color-error)]">
          {error}{" "}
          <button type="button" className="text-foreground underline underline-offset-2" onClick={() => setError(null)}>
            Dismiss
          </button>
        </p>
      )}

      {dialog && <ProfileDialog mode={dialog.mode} initial={dialog.form} onClose={() => setDialog(null)} />}
      {bulk && (
        <BulkEdit
          profiles={bulk}
          onClose={() => {
            setBulk(null);
            setPicked(new Set());
          }}
        />
      )}
      {deleting && <DeleteDialog profile={deleting} onClose={() => setDeleting(null)} onDeleted={() => {
        // The focused row is gone: move to its neighbour once the dialog has let go of focus.
        const n = items.findIndex((x) => x.key === `p:${deleting.id}`);
        const next = items[n + 1] ?? items[n - 1] ?? items[0]!;
        setTimeout(() => focus(next.key));
      }} />}
    </>
  );
}

function Header({ onNew }: { onNew?: () => void }) {
  return (
    <div className="flex h-9 shrink-0 items-center justify-between pr-[var(--space-2xs)] pl-[var(--space-sm)]">
      <h2 className="text-[length:var(--text-xs)] font-semibold tracking-[0.06em] text-muted-foreground uppercase">Profiles</h2>
      {onNew && (
        <div className="flex">
          <Tooltip>
            <TooltipTrigger asChild>
              <Button variant="ghost" size="icon-sm" aria-label="Import Profiles" onClick={() => useStore.getState().setImporting(true)}>
                <Import aria-hidden />
              </Button>
            </TooltipTrigger>
            <TooltipContent>Import from PuTTY, ssh config or MobaXterm</TooltipContent>
          </Tooltip>
          <Tooltip>
            <TooltipTrigger asChild>
              <Button variant="ghost" size="icon-sm" aria-label="New Profile" onClick={onNew}>
                <Plus aria-hidden />
              </Button>
            </TooltipTrigger>
            <TooltipContent>New Profile</TooltipContent>
          </Tooltip>
        </div>
      )}
    </div>
  );
}

export function Sidebar() {
  const vault = useStore((s) => s.vault);
  const profiles = useStore((s) => s.profiles);

  return (
    <aside aria-label="Profiles sidebar" className="flex w-64 min-h-0 shrink-0 flex-col border-r border-border bg-card">
      {!profiles && <Header />}
      {!vault ? (
        <div aria-busy="true" />
      ) : profiles ? (
        <Tree profiles={profiles} />
      ) : !vault.exists ? (
        <div className="grid gap-[var(--space-sm)] px-[var(--space-sm)]">
          <p className="text-muted-foreground">Profiles are kept in your Vault, encrypted with one password.</p>
          <div>
            <Button size="sm" onClick={() => useStore.getState().openVault()}>
              Create your Vault
            </Button>
          </div>
        </div>
      ) : (
        <div className="grid gap-[var(--space-sm)] px-[var(--space-sm)]">
          <p className="text-muted-foreground">The Vault is locked. Unlock it to see your Profiles.</p>
          <UnlockForm compact />
        </div>
      )}
    </aside>
  );
}
