import { useRef, useState } from "react";
import { Trash2, Upload } from "lucide-react";
import { Button } from "@/components/ui/button";
import { useStore } from "@/store";
import type { Theme } from "@/theme/types";

/** A few lines of real-looking shell output in the theme's own palette. */
function Sample({ t }: { t: Theme }) {
  const a = (i: number) => ({ color: t.ansi[i] });
  return (
    <pre aria-hidden className="m-0 overflow-hidden p-[var(--space-sm)] font-mono text-[11px] leading-[1.5]" style={{ background: t.background, color: t.foreground }}>
      <span style={a(4)}>~/terminax</span> <span style={a(3)}>main</span> <span style={a(2)}>✓</span>
      {"\n"}
      <span style={a(2)}>❯</span> ls
      {"\n"}
      <span style={a(4)}>crates/</span>  <span style={a(4)}>docs/</span>  <span style={a(2)}>run.sh</span>  LICENSE
      {"\n"}
      <span style={a(2)}>❯</span> git status --short
      {"\n"}
      <span style={a(1)}> M</span> ui/src/app.tsx{"  "}
      <span style={a(2)}>A</span> <span style={{ background: t.selection }}>LICENSE</span>
      {"\n"}
      <span className="flex gap-px pt-[var(--space-2xs)]">
        {t.ansi.slice(0, 8).map((c, i) => (
          <span key={i} className="h-1.5 flex-1" style={{ background: c }} />
        ))}
      </span>
    </pre>
  );
}

export function ThemeGallery() {
  const themes = useStore((s) => s.themes);
  const current = useStore((s) => s.config.appearance.theme);
  const { updateConfig, importTheme, deleteTheme } = useStore.getState();
  const file = useRef<HTMLInputElement>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const pick = (id: string) => updateConfig((c) => void (c.appearance.theme = id));

  const onKeyDown = (e: React.KeyboardEvent, i: number) => {
    const cols = Math.max(1, Math.round((e.currentTarget.parentElement?.clientWidth ?? 600) / (e.currentTarget.clientWidth || 200)));
    const d = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: cols, ArrowUp: -cols }[e.key];
    if (d === undefined) return;
    e.preventDefault();
    const next = themes[Math.max(0, Math.min(themes.length - 1, i + d))];
    if (next) {
      pick(next.id);
      document.getElementById(`theme-${next.id}`)?.focus();
    }
  };

  return (
    <div className="grid gap-[var(--space-md)]">
      <div role="radiogroup" aria-label="Terminal theme" className="grid grid-cols-[repeat(auto-fill,minmax(min(100%,13.5rem),1fr))] gap-[var(--space-sm)]">
        {themes.map((t, i) => {
          const selected = t.id === current;
          return (
            <div key={t.id} className="group relative min-w-0">
              <button
                id={`theme-${t.id}`}
                type="button"
                role="radio"
                aria-checked={selected}
                tabIndex={selected ? 0 : -1}
                onClick={() => pick(t.id)}
                onKeyDown={(e) => onKeyDown(e, i)}
                className={[
                  "block w-full overflow-hidden rounded-[var(--radius-card)] border text-left outline-none transition-[border-color] duration-[var(--dur-micro)]",
                  "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--color-focus)] focus-visible:transition-none",
                  selected ? "border-[var(--color-accent)]" : "border-border hover:border-[var(--color-muted)]",
                ].join(" ")}
              >
                <Sample t={t} />
                <span className="flex items-center justify-between gap-[var(--space-xs)] border-t border-border bg-card px-[var(--space-sm)] py-[var(--space-xs)]">
                  <span className={`truncate ${selected ? "font-semibold text-foreground" : "text-[var(--color-ink-2)]"}`}>{t.name}</span>
                  <span className="shrink-0 text-xs text-muted-foreground">{selected ? "In use" : t.builtin ? "" : "Imported"}</span>
                </span>
              </button>
              {!t.builtin && (
                <button
                  type="button"
                  aria-label={`Delete ${t.name}`}
                  onClick={() => void deleteTheme(t.id).catch((e) => setError(String(e)))}
                  className="absolute right-[var(--space-2xs)] top-[var(--space-2xs)] grid size-7 place-items-center rounded-[var(--radius-sm)] bg-card text-muted-foreground opacity-0 transition-opacity duration-[var(--dur-micro)] hover:text-[var(--color-error)] group-hover:opacity-100 focus-visible:opacity-100 focus-visible:outline-2 focus-visible:outline-[var(--color-focus)] focus-visible:transition-none"
                >
                  <Trash2 className="size-3.5" aria-hidden />
                </button>
              )}
            </div>
          );
        })}
      </div>
      <div className="flex flex-wrap items-center gap-[var(--space-sm)]">
        <input
          ref={file}
          type="file"
          accept=".itermcolors,.json,.yaml,.yml"
          className="visually-hidden"
          tabIndex={-1}
          aria-hidden
          onChange={async (e) => {
            const f = e.target.files?.[0];
            e.target.value = "";
            if (!f) return;
            setBusy(true);
            setError(null);
            try {
              const t = await importTheme(f);
              pick(t.id);
            } catch (err) {
              setError(String(err).replace(/^Error: /, ""));
            } finally {
              setBusy(false);
            }
          }}
        />
        <Button type="button" variant="outline" disabled={busy} onClick={() => file.current?.click()}>
          <Upload aria-hidden />
          {busy ? "Importing…" : "Import a theme"}
        </Button>
        <span className="text-muted-foreground">iTerm2 .itermcolors, Windows Terminal .json, or base16 .yaml</span>
      </div>
      {error && (
        <p role="alert" className="text-[var(--color-error)]">
          {error}
        </p>
      )}
    </div>
  );
}
