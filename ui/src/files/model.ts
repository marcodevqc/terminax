// The File Panel's pure parts: paths, sorting, formatting. Paths are the backend's UI form
// (sftp.rs `path_to_ui`): plain strings that round-trip bytes that are not UTF-8.

export type Kind = "dir" | "file" | "link" | "other";
export type Entry = { name: string; kind: Kind; size: number; modified: number | null; mode: number | null; target: string | null };
export type SortKey = "name" | "size" | "modified" | "mode";
export type SortDir = "asc" | "desc";

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });

/** Folders first (links to folders are not known without a stat, so they sort as files). */
export function sortEntries(list: Entry[], key: SortKey, dir: SortDir): Entry[] {
  const sign = dir === "asc" ? 1 : -1;
  const by = (a: Entry, b: Entry): number => {
    switch (key) {
      case "size": return a.size - b.size;
      case "modified": return (a.modified ?? 0) - (b.modified ?? 0);
      case "mode": return (a.mode ?? 0) - (b.mode ?? 0);
      default: return 0;
    }
  };
  return [...list].sort((a, b) => {
    const da = a.kind === "dir" ? 0 : 1;
    const db = b.kind === "dir" ? 0 : 1;
    if (da !== db) return da - db;
    // Ties on size or date fall back to the name, always A to Z.
    return key === "name" ? sign * collator.compare(a.name, b.name) : sign * by(a, b) || collator.compare(a.name, b.name);
  });
}

export const visible = (list: Entry[], hidden: boolean) => (hidden ? list : list.filter((e) => !e.name.startsWith(".")));

export function parentPath(p: string): string {
  const t = p.replace(/\/+$/, "");
  const i = t.lastIndexOf("/");
  return i <= 0 ? "/" : t.slice(0, i);
}

export const joinPath = (dir: string, name: string) => (dir.endsWith("/") ? dir + name : `${dir}/${name}`);

export function breadcrumbs(p: string): { name: string; path: string }[] {
  const out = [{ name: "/", path: "/" }];
  let at = "";
  for (const part of p.split("/").filter(Boolean)) {
    at += "/" + part;
    out.push({ name: part, path: at });
  }
  return out;
}

const UNITS = ["B", "KB", "MB", "GB", "TB", "PB"];
export function formatSize(n: number): string {
  let i = 0;
  let v = n;
  while (v >= 1024 && i < UNITS.length - 1) {
    v /= 1024;
    i++;
  }
  return `${i === 0 || v >= 10 ? Math.round(v) : Math.round(v * 10) / 10} ${UNITS[i]}`;
}

const dateFmt = new Intl.DateTimeFormat(undefined, { year: "numeric", month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
export const formatDate = (t: number | null) => (t === null ? "" : dateFmt.format(new Date(t * 1000)));

export function formatMode(mode: number | null, kind: Kind): string {
  if (mode === null) return "";
  const type = kind === "dir" ? "d" : kind === "link" ? "l" : "-";
  const bit = (b: number, c: string) => (mode & b ? c : "-");
  const exec = (x: number, special: number, on: string, off: string) => (mode & special ? (mode & x ? on : off) : mode & x ? "x" : "-");
  return (
    type +
    bit(0o400, "r") + bit(0o200, "w") + exec(0o100, 0o4000, "s", "S") +
    bit(0o40, "r") + bit(0o20, "w") + exec(0o10, 0o2000, "s", "S") +
    bit(0o4, "r") + bit(0o2, "w") + exec(0o1, 0o1000, "t", "T")
  );
}

/** Three or four octal digits, as chmod takes them. */
export const parseOctal = (s: string): number | null => (/^[0-7]{3,4}$/.test(s.trim()) ? parseInt(s.trim(), 8) : null);

/** Index of the next entry after `from` whose name starts with `prefix`, wrapping; -1 if none. */
export function typeahead(list: Entry[], prefix: string, from: number): number {
  const p = prefix.toLowerCase();
  // A repeated single letter moves on; a longer prefix may stay on the current row.
  const start = p.length === 1 ? from + 1 : from;
  for (let k = 0; k < list.length; k++) {
    const i = (start + k) % list.length;
    if (list[i]!.name.toLowerCase().startsWith(p)) return i;
  }
  return -1;
}

/**
 * The folder an OSC 7 report names, if it is a plain absolute path. It is only a hint: the
 * panel opens it through SFTP like any typed path, so the worst a hostile one does is fail.
 */
export function folderHint(cwd: string | null): string | null {
  if (!cwd || !cwd.startsWith("/") || cwd.length > 4096 || /\p{Cc}/u.test(cwd)) return null;
  return cwd.length > 1 ? cwd.replace(/\/+$/, "") : cwd;
}

/**
 * Typed into the shell, only after the user confirms, to make it report its folder (OSC 7) at
 * each prompt. Each starts with a space: kept out of history with ignorespace (bash) and
 * hist_ignore_space (zsh, e.g. oh-my-zsh). Bash also deletes its own entry by number when it
 * was saved anyway (bash 4 and 5). zsh cannot: by default it writes no history file, but its
 * up-arrow list shows the line for that login unless hist_ignore_space is set.
 */
export const FOLLOW_LINES = {
  bash: ` __terminax_osc7() { printf '\\e]7;file://%s%s\\e\\\\' "$HOSTNAME" "$PWD"; }; PROMPT_COMMAND="__terminax_osc7\${PROMPT_COMMAND:+;$PROMPT_COMMAND}"; case "$(history 1)" in *__terminax_osc7*) read -r __t _ <<< "$(history 1)"; history -d "$__t"; unset __t;; esac`,
  zsh: ` __terminax_osc7() { printf '\\e]7;file://%s%s\\e\\\\' "$HOST" "$PWD"; }; precmd_functions+=(__terminax_osc7)`,
} as const;
export type FollowShell = keyof typeof FOLLOW_LINES;
