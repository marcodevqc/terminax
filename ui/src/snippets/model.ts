// Snippets (M6-01): saved commands with variables. `{{name}}` is asked for when it runs,
// `{{name:default}}` pre-fills the answer, and the Pane fills `{{profile.host}}`,
// `{{profile.user}}`, `{{profile.port}}`, `{{profile.name}}` and `{{cwd}}`. `{{{{` is a literal
// `{{`. Nothing here reads a secret: no variable reaches passwords or keys.

export type Snippet = {
  id: string;
  name: string;
  body: string;
  tags: string[];
  /** The Profiles it is offered for; empty means every Pane. */
  profiles: string[];
  /** Send a newline after the body; otherwise it is left on the prompt to check. */
  run: boolean;
  /** Shown on the button bar. */
  pinned: boolean;
  /** Keys that run it from anywhere (M6-09). */
  keys?: string | null;
};

export const MAX_SNIPPETS = 1000;
export const MAX_BODY = 64 * 1024;

export type Part = { text: string } | { name: string; default: string | null };
export type Ask = { name: string; default: string | null };

/** What the Pane fills by itself. */
export type Context = Partial<Record<"profile.host" | "profile.user" | "profile.port" | "profile.name" | "cwd", string>>;
const FILLED = new Set(["profile.host", "profile.user", "profile.port", "profile.name", "cwd"]);

const NAME = /^[A-Za-z_][\w.-]*$/;

// The cwd comes from the server's output (OSC 7), so a hostile server could plant shell syntax
// in it, and Broadcast Input would carry it to other Panes. A Pane value outside this set is
// asked for instead, pre-filled, so the user sees it before it is typed.
const PLAIN = /^[\w@%+=:,./~-]+$/;

/** A name the Pane fills by itself: it must never be typed empty. */
export const paneFilled = (name: string) => FILLED.has(name);

/** The Pane's value for `name` when it is safe to type unseen. */
function trusted(name: string, ctx: Context): string | undefined {
  const v = FILLED.has(name) ? ctx[name as keyof Context] : undefined;
  return v !== undefined && PLAIN.test(v) ? v : undefined;
}

export function parse(body: string): Part[] {
  const out: Part[] = [];
  const text = (t: string) => {
    if (!t) return;
    const last = out[out.length - 1];
    if (last && "text" in last) last.text += t;
    else out.push({ text: t });
  };
  let i = 0;
  while (i < body.length) {
    const open = body.indexOf("{{", i);
    if (open < 0) {
      text(body.slice(i));
      break;
    }
    text(body.slice(i, open));
    if (body.startsWith("{{{{", open)) {
      text("{{");
      i = open + 4;
      continue;
    }
    const close = body.indexOf("}}", open + 2);
    const inner = close < 0 ? null : body.slice(open + 2, close);
    const colon = inner?.indexOf(":") ?? -1;
    const name = inner === null ? "" : colon < 0 ? inner : inner.slice(0, colon);
    if (inner === null || !NAME.test(name) || (name === "wait" && colon > 0)) {
      // Not a variable: keep the braces as typed (awk, jq and shells use them). A Macro's
      // `{{wait:text}}` stays too: replay reads it (macro.ts), and variables in it are filled.
      text("{{");
      i = open + 2;
      continue;
    }
    out.push({ name, default: colon < 0 ? null : inner.slice(colon + 1) });
    i = close + 2;
  }
  return out;
}

/** The variables to ask for, once each, in the order they first appear: the user's own, and
 * Pane values too odd to type unseen (pre-filled with that value). */
export function asks(body: string, ctx: Context = {}): Ask[] {
  const seen = new Map<string, Ask>();
  for (const p of parse(body)) {
    if (!("name" in p) || seen.has(p.name)) continue;
    if (!FILLED.has(p.name)) seen.set(p.name, { name: p.name, default: p.default });
    else if (trusted(p.name, ctx) === undefined) {
      const v = ctx[p.name as keyof Context];
      // Untrusted: asked, shown pre-filled. Missing: asked unless the Snippet has a default.
      if (v !== undefined) seen.set(p.name, { name: p.name, default: v });
      else if (p.default === null) seen.set(p.name, { name: p.name, default: null });
    }
  }
  return [...seen.values()];
}

/** The text to type: answers first, then the Pane's own values, then each default. Throws on
 * a Pane value with none of these: typed as nothing it could change what the command does. */
export function fill(body: string, answers: Record<string, string>, ctx: Context): string {
  return parse(body)
    .map((p) => {
      if ("text" in p) return p.text;
      const v = answers[p.name] ?? trusted(p.name, ctx) ?? p.default ?? "";
      if (!v && FILLED.has(p.name)) throw new Error(`No value for {{${p.name}}}`);
      return v;
    })
    .join("");
}

/** The Snippets offered in a Pane: global ones and those for its Profile. */
export function offered(all: Snippet[], profile: string | null): Snippet[] {
  return all.filter((s) => s.profiles.length === 0 || (profile !== null && s.profiles.includes(profile)));
}

/** `list` with the pinned Snippet `id` moved `by` places among the pinned ones shown. */
export function movePinned(list: Snippet[], shown: Snippet[], id: string, by: number): Snippet[] {
  const at = shown.findIndex((s) => s.id === id);
  const to = shown[at + by];
  if (at < 0 || !to) return list;
  const from = list.findIndex((s) => s.id === id);
  const dest = list.findIndex((s) => s.id === to.id);
  const next = [...list];
  next.splice(dest, 0, ...next.splice(from, 1));
  return next;
}
