import { useEffect, useRef, useState } from "react";
import { ArrowDown, ArrowUp, CaseSensitive, Regex, X } from "lucide-react";
import { useStore } from "@/store";
import { getHost } from "./host";

const btn =
  "grid size-7 place-items-center rounded-[var(--radius-sm)] text-muted-foreground transition-[background-color,color] duration-[var(--dur-micro)] hover:bg-secondary hover:text-foreground aria-pressed:text-[var(--color-accent)] focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-[var(--color-focus)] focus-visible:transition-none";

export function FindBar({ paneId, onClose }: { paneId: string; onClose: () => void }) {
  const input = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [caseSensitive, setCase] = useState(false);
  const [regex, setRegex] = useState(false);
  const [result, setResult] = useState<{ index: number; count: number } | null>(null);
  const [invalid, setInvalid] = useState(false);
  const chrome = useStore((s) => s.chrome);
  const search = getHost(paneId)?.search;

  useEffect(() => input.current?.focus(), []);

  useEffect(() => {
    if (!search) return;
    const sub = search.onDidChangeResults((r) => setResult({ index: r.resultIndex, count: r.resultCount }));
    return () => {
      sub.dispose();
      search.clearDecorations();
    };
  }, [search]);

  const run = (dir: 1 | -1, incremental = false) => {
    if (!search || !chrome) return;
    if (!query) {
      search.clearDecorations();
      setResult(null);
      return;
    }
    if (regex) {
      try {
        new RegExp(query);
        setInvalid(false);
      } catch {
        setInvalid(true);
        return;
      }
    }
    const opts = {
      caseSensitive,
      regex,
      incremental,
      decorations: {
        matchBackground: chrome.paper3,
        matchOverviewRuler: chrome.muted,
        activeMatchBackground: chrome.accent + "66",
        activeMatchBorder: chrome.accent,
        activeMatchColorOverviewRuler: chrome.accent,
      },
    };
    if (dir > 0) search.findNext(query, opts);
    else search.findPrevious(query, opts);
  };

  // Search as you type; `run` reads the latest state on every render.
  useEffect(() => run(1, true), [query, caseSensitive, regex]);

  const status = !query ? "" : invalid ? "Invalid pattern" : !result ? "" : result.count === 0 ? "No results" : result.index < 0 ? `${result.count}+ results` : `${result.index + 1} of ${result.count}`;

  return (
    <div
      role="search"
      className="absolute right-[var(--space-md)] top-[var(--space-xs)] z-[var(--z-dropdown)] flex items-center gap-[var(--space-2xs)] rounded-[var(--radius-card)] border border-border bg-card p-[var(--space-2xs)] shadow-[var(--shadow-card)] animate-in fade-in-0 slide-in-from-top-1 duration-150"
    >
      <input
        ref={input}
        aria-label="Find in pane"
        aria-invalid={invalid}
        placeholder="Find"
        value={query}
        onChange={(e) => setQuery(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") run(e.shiftKey ? -1 : 1);
          else if (e.key === "Escape") onClose();
        }}
        className="h-7 w-52 rounded-[var(--radius-sm)] bg-background px-[var(--space-xs)] text-foreground placeholder:text-muted-foreground outline-none focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-[var(--color-focus)] aria-invalid:outline-[var(--color-error)]"
      />
      <span role="status" aria-live="polite" className="min-w-20 px-[var(--space-2xs)] text-xs tabular-nums text-muted-foreground">
        {status}
      </span>
      <button type="button" className={btn} aria-label="Match case" aria-pressed={caseSensitive} onClick={() => setCase((v) => !v)}>
        <CaseSensitive className="size-4" aria-hidden />
      </button>
      <button type="button" className={btn} aria-label="Use regular expression" aria-pressed={regex} onClick={() => setRegex((v) => !v)}>
        <Regex className="size-4" aria-hidden />
      </button>
      <button type="button" className={btn} aria-label="Previous match" onClick={() => run(-1)}>
        <ArrowUp className="size-4" aria-hidden />
      </button>
      <button type="button" className={btn} aria-label="Next match" onClick={() => run(1)}>
        <ArrowDown className="size-4" aria-hidden />
      </button>
      <button type="button" className={btn} aria-label="Close find" onClick={onClose}>
        <X className="size-4" aria-hidden />
      </button>
    </div>
  );
}
