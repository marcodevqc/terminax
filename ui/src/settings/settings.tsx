import { useId, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { inTauri, vaultChangePassword, vaultSetKeychain } from "@/lib/ipc";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Slider } from "@/components/ui/slider";
import { Switch } from "@/components/ui/switch";
import { setRestore } from "@/workspace/persist";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { activeTheme, useStore } from "@/store";
import { fontStack, FONT_STACKS } from "@/terminal/host";
import type { Config } from "@/theme/types";
import { SHORTCUTS } from "@/workspace/shortcuts";
import { ThemeGallery } from "./theme-gallery";

const set = (fn: (c: Config) => void) => useStore.getState().updateConfig(fn);

function Row({ label, hint, children, htmlFor }: { label: string; hint?: string; children: ReactNode; htmlFor?: string }) {
  return (
    <div className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-[var(--space-lg)] gap-y-[var(--space-3xs)] border-b border-border py-[var(--space-sm)] last:border-b-0">
      <div className="min-w-0">
        <label htmlFor={htmlFor} className="text-foreground">
          {label}
        </label>
        {hint && <p className="text-muted-foreground">{hint}</p>}
      </div>
      <div className="flex items-center justify-end gap-[var(--space-xs)]">{children}</div>
    </div>
  );
}

function Choice<T extends string>({ value, options, onChange, label }: { value: T; options: [T, string][]; onChange: (v: T) => void; label: string }) {
  return (
    <ToggleGroup type="single" variant="outline" size="sm" aria-label={label} value={value} onValueChange={(v) => v && onChange(v as T)}>
      {options.map(([v, l]) => (
        <ToggleGroupItem key={v} value={v} className="px-[var(--space-sm)] data-[state=on]:text-foreground data-[state=on]:shadow-[inset_0_-2px_0_var(--color-accent)]">
          {l}
        </ToggleGroupItem>
      ))}
    </ToggleGroup>
  );
}

function Section({ id, title, intro, children }: { id: string; title: string; intro?: string; children: ReactNode }) {
  return (
    <section aria-labelledby={id} className="grid gap-[var(--space-sm)]">
      <div className="grid gap-[var(--space-3xs)]">
        <h2 id={id} className="text-[length:var(--text-lg)] font-semibold tracking-[var(--tracking-display)] text-foreground">
          {title}
        </h2>
        {intro && <p className="text-muted-foreground">{intro}</p>}
      </div>
      {children}
    </section>
  );
}

function FontPreview() {
  const t = useStore((s) => s.config.terminal);
  const theme = useStore((s) => activeTheme(s));
  return (
    <div
      aria-label="Font preview"
      className="overflow-hidden rounded-[var(--radius-card)] border border-border p-[var(--space-md)]"
      style={{ background: theme.background, color: theme.foreground, fontFamily: fontStack(t.font_family), fontSize: t.font_size, lineHeight: t.line_height, fontVariantLigatures: t.ligatures ? "normal" : "none" }}
    >
      <div>
        <span style={{ color: theme.ansi[5] }}>fn</span> main() {"{"} <span style={{ color: theme.ansi[8] }}>{"// => != <= >= -> ::"}</span>
      </div>
      <div>
        {"  "}
        <span style={{ color: theme.ansi[4] }}>{"\uf07b"} src</span> <span style={{ color: theme.ansi[2] }}>{"\ue725"} main</span> <span style={{ color: theme.ansi[3] }}>0O 1lI |</span>
      </div>
      <div>{"}"}</div>
    </div>
  );
}

function Appearance() {
  const accent = useStore((s) => s.config.appearance.accent);
  const density = useStore((s) => s.config.appearance.density);
  const bar = useStore((s) => s.config.appearance.snippet_bar);
  const id = useId();
  const theme = useStore((s) => activeTheme(s));
  const swatches = Array.from(new Set([theme.accent, ...theme.ansi.slice(9, 15)].filter((c): c is string => !!c)));
  return (
    <Section id="s-appearance" title="Appearance" intro="The window takes its colours from the terminal theme.">
      <ThemeGallery />
      <div>
        <Row label="Accent" hint="Marks the active tab, selection and focus.">
          <div role="radiogroup" aria-label="Accent colour" className="flex items-center gap-[var(--space-2xs)]">
            <button
              type="button"
              role="radio"
              aria-checked={accent === null}
              onClick={() => set((c) => void (c.appearance.accent = null))}
              className="h-7 rounded-[var(--radius-sm)] border border-border px-[var(--space-xs)] text-muted-foreground aria-checked:border-[var(--color-accent)] aria-checked:text-foreground focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--color-focus)]"
            >
              Theme
            </button>
            {swatches.map((c) => (
              <button
                key={c}
                type="button"
                role="radio"
                aria-checked={accent === c}
                aria-label={`Accent ${c}`}
                onClick={() => set((cfg) => void (cfg.appearance.accent = c))}
                className="size-7 rounded-[var(--radius-sm)] border-2 border-transparent aria-checked:border-foreground focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--color-focus)]"
                style={{ background: c }}
              />
            ))}
          </div>
        </Row>
        <Row label="Density" hint="Height of the tab and status bars.">
          <Choice label="Density" value={density} options={[["comfortable", "Comfortable"], ["compact", "Compact"]]} onChange={(v) => set((c) => void (c.appearance.density = v))} />
        </Row>
        <Row label="Snippet button bar" htmlFor={`${id}-bar`} hint="Pinned Snippets under the Tabs, one click to type them. Needs the Vault unlocked.">
          <Switch id={`${id}-bar`} checked={bar} onCheckedChange={(v) => set((c) => void (c.appearance.snippet_bar = v))} />
        </Row>
      </div>
    </Section>
  );
}

function Terminal() {
  const t = useStore((s) => s.config.terminal);
  const id = useId();
  const builtIn = Object.keys(FONT_STACKS);
  const [custom, setCustom] = useState(!builtIn.includes(t.font_family));
  return (
    <Section id="s-terminal" title="Terminal" intro="Changes apply to open panes as you make them.">
      <FontPreview />
      <div>
        <Row label="Font" htmlFor={`${id}-font`} hint="JetBrains Mono and Geist Mono ship with the app, with Nerd Font icons.">
          <Select
            value={custom ? "__custom" : t.font_family}
            onValueChange={(v) => {
              if (v === "__custom") return setCustom(true);
              setCustom(false);
              set((c) => void (c.terminal.font_family = v));
            }}
          >
            <SelectTrigger id={`${id}-font`} className="w-44">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {builtIn.map((f) => (
                <SelectItem key={f} value={f}>
                  {f}
                </SelectItem>
              ))}
              <SelectItem value="__custom">Installed font…</SelectItem>
            </SelectContent>
          </Select>
          {custom && (
            <Input
              aria-label="Installed font name"
              className="w-44"
              placeholder="Fira Code"
              defaultValue={builtIn.includes(t.font_family) ? "" : t.font_family}
              onBlur={(e) => e.target.value.trim() && set((c) => void (c.terminal.font_family = e.target.value.trim()))}
            />
          )}
        </Row>
        <Row label="Font size" hint={`${t.font_size} px`}>
          <Slider aria-label="Font size" className="w-48" min={8} max={32} step={0.5} value={[t.font_size]} onValueChange={([v]) => v !== undefined && set((c) => void (c.terminal.font_size = v))} />
        </Row>
        <Row label="Line height" hint={t.line_height.toFixed(2)}>
          <Slider aria-label="Line height" className="w-48" min={0.8} max={2} step={0.05} value={[t.line_height]} onValueChange={([v]) => v !== undefined && set((c) => void (c.terminal.line_height = Math.round(v * 100) / 100))} />
        </Row>
        <Row label="Ligatures" htmlFor={`${id}-lig`} hint="Draws => and != as single glyphs in fonts that have them.">
          <Switch id={`${id}-lig`} checked={t.ligatures} onCheckedChange={(v) => set((c) => void (c.terminal.ligatures = v))} />
        </Row>
        <Row label="Cursor">
          <Choice label="Cursor style" value={t.cursor_style} options={[["block", "Block"], ["bar", "Bar"], ["underline", "Underline"]]} onChange={(v) => set((c) => void (c.terminal.cursor_style = v))} />
        </Row>
        <Row label="Blinking cursor" htmlFor={`${id}-blink`}>
          <Switch id={`${id}-blink`} checked={t.cursor_blink} onCheckedChange={(v) => set((c) => void (c.terminal.cursor_blink = v))} />
        </Row>
        <Row label="Scrollback" htmlFor={`${id}-sb`} hint="Lines kept per pane, up to 1,000,000.">
          <Input
            id={`${id}-sb`}
            type="number"
            inputMode="numeric"
            min={0}
            max={1_000_000}
            step={1000}
            className="w-32 text-right tabular-nums"
            defaultValue={t.scrollback}
            onBlur={(e) => {
              const v = Math.round(Number(e.target.value));
              if (Number.isFinite(v) && v >= 0 && v <= 1_000_000) set((c) => void (c.terminal.scrollback = v));
              else e.target.value = String(t.scrollback);
            }}
          />
        </Row>
        <Row label="Bell">
          <Choice label="Bell" value={t.bell} options={[["none", "Off"], ["visual", "Flash"], ["sound", "Sound"]]} onChange={(v) => set((c) => void (c.terminal.bell = v))} />
        </Row>
        <Row label="Copy on select" htmlFor={`${id}-cos`}>
          <Switch id={`${id}-cos`} checked={t.copy_on_select} onCheckedChange={(v) => set((c) => void (c.terminal.copy_on_select = v))} />
        </Row>
        <Row label="Right click">
          <Choice label="Right click" value={t.right_click} options={[["menu", "Menu"], ["paste", "Paste"], ["select-word", "Select word"]]} onChange={(v) => set((c) => void (c.terminal.right_click = v))} />
        </Row>
        <Row label="Show Server Stats for SSH Panes" htmlFor={`${id}-stats`} hint="CPU, memory, network and disk of the server, from a read-only command on it. Each Profile can override this.">
          <Switch id={`${id}-stats`} checked={t.server_stats} onCheckedChange={(v) => set((c) => void (c.terminal.server_stats = v))} />
        </Row>
        <Row label="Built-in highlights" htmlFor={`${id}-hl`} hint="Colours errors, warnings, IP addresses and UUIDs in what Panes print. Your own highlights and triggers are in the Vault.">
          <Switch id={`${id}-hl`} checked={t.builtin_highlights} onCheckedChange={(v) => set((c) => void (c.terminal.builtin_highlights = v))} />
        </Row>
        <Row label="Renderer" hint="Auto uses the GPU and falls back to the DOM if WebGL fails.">
          <Choice label="Renderer" value={t.renderer} options={[["auto", "Auto"], ["webgl", "WebGL"], ["dom", "DOM"]]} onChange={(v) => set((c) => void (c.terminal.renderer = v))} />
        </Row>
      </div>
    </Section>
  );
}

function Shell() {
  const sh = useStore((s) => s.config.shell);
  const id = useId();
  return (
    <Section id="s-shell" title="Shell" intro="Used by new panes. Leave empty for your login shell, or PowerShell on Windows.">
      <div>
        <Row label="Program" htmlFor={`${id}-prog`}>
          <Input
            id={`${id}-prog`}
            className="w-64 font-mono"
            placeholder="Login shell"
            spellCheck={false}
            autoComplete="off"
            defaultValue={sh.program ?? ""}
            onBlur={(e) => set((c) => void (c.shell.program = e.target.value.trim() || null))}
          />
        </Row>
        <Row label="Arguments" htmlFor={`${id}-args`} hint="Separated by spaces.">
          <Input
            id={`${id}-args`}
            className="w-64 font-mono"
            placeholder="-l"
            spellCheck={false}
            autoComplete="off"
            defaultValue={sh.args.join(" ")}
            // shortcut: splits on spaces, so an argument cannot contain one; add quoting if anyone needs it.
            onBlur={(e) => set((c) => void (c.shell.args = e.target.value.split(/\s+/).filter(Boolean)))}
          />
        </Row>
      </div>
    </Section>
  );
}

function Editor() {
  const f = useStore((s) => s.config.files);
  const id = useId();
  return (
    <Section id="s-editor" title="Editing remote files" intro="“Edit in your editor” in the File Panel opens a copy here; each save goes back to the server. Leave empty for the program your system opens that kind of file with.">
      <div>
        <Row label="Editor" htmlFor={`${id}-ed`}>
          <Input id={`${id}-ed`} className="w-64 font-mono" placeholder="System default" spellCheck={false} autoComplete="off" defaultValue={f.editor} onBlur={(e) => set((c) => void (c.files.editor = e.target.value.trim()))} />
        </Row>
        <Row label="Arguments" htmlFor={`${id}-edargs`} hint="Before the file. Separated by spaces, e.g. --new-window.">
          <Input
            id={`${id}-edargs`}
            className="w-64 font-mono"
            spellCheck={false}
            autoComplete="off"
            defaultValue={f.editor_args.join(" ")}
            onBlur={(e) => set((c) => void (c.files.editor_args = e.target.value.split(/\s+/).filter(Boolean)))}
          />
        </Row>
      </div>
    </Section>
  );
}

const AUTO_LOCK: [string, string][] = [
  ["0", "Never"],
  ["5", "5 min"],
  ["15", "15 min"],
  ["30", "30 min"],
  ["60", "1 hour"],
];

function ChangePassword() {
  const id = useId();
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [again, setAgain] = useState("");
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<{ ok: boolean; text: string } | null>(null);
  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    if ([...next].length < 8) return setNote({ ok: false, text: "Use at least 8 characters." });
    if (next !== again) return setNote({ ok: false, text: "The new passwords differ." });
    setBusy(true);
    setNote(null);
    try {
      await vaultChangePassword(current, next);
      setCurrent(""), setNext(""), setAgain("");
      setNote({ ok: true, text: "Password changed. The Vault was re-encrypted with a new key." });
      await useStore.getState().refreshVault();
    } catch (err) {
      setNote({ ok: false, text: String(err instanceof Error ? err.message : err) });
    } finally {
      setBusy(false);
    }
  };
  const field = (label: string, v: string, set: (s: string) => void, ac: string, n: number) => (
    <div className="grid gap-[var(--space-3xs)]">
      <label htmlFor={`${id}-${n}`} className="text-foreground">
        {label}
      </label>
      <Input id={`${id}-${n}`} type="password" value={v} autoComplete={ac} onChange={(e) => (set(e.target.value), setNote(null))} className="font-mono" />
    </div>
  );
  return (
    <form onSubmit={submit} aria-busy={busy} className="grid gap-[var(--space-sm)] py-[var(--space-sm)] sm:grid-cols-3">
      {field("Current password", current, setCurrent, "current-password", 1)}
      {field("New password", next, setNext, "new-password", 2)}
      {field("New password again", again, setAgain, "new-password", 3)}
      <div className="flex flex-wrap items-center gap-[var(--space-sm)] sm:col-span-3">
        <Button type="submit" variant="outline" disabled={busy || !current || !next}>
          {busy ? "Changing…" : "Change password"}
        </Button>
        {note && (
          <p role={note.ok ? "status" : "alert"} className={note.ok ? "text-[var(--color-ink-2)]" : "text-[var(--color-error)]"}>
            {note.text}
          </p>
        )}
      </div>
    </form>
  );
}

function VaultSettings() {
  const id = useId();
  const minutes = useStore((s) => s.config.vault.auto_lock_minutes);
  const restoreOn = useStore((s) => s.config.vault.restore_workspace);
  const vault = useStore((s) => s.vault);
  const [keychainError, setKeychainError] = useState<string | null>(null);
  const toggleKeychain = async (on: boolean) => {
    setKeychainError(null);
    try {
      await vaultSetKeychain(on);
    } catch (err) {
      setKeychainError(String(err instanceof Error ? err.message : err));
    }
    await useStore.getState().refreshVault();
  };
  return (
    <Section id="s-vault" title="Vault" intro="The encrypted file that holds Profiles, Known Hosts and saved passwords.">
      {!vault?.unlocked ? (
        <div className="flex flex-wrap items-center gap-[var(--space-sm)] border-b border-border py-[var(--space-sm)]">
          <p className="text-muted-foreground">{vault?.exists ? "Unlock the Vault to change these." : "No Vault yet."}</p>
          <Button variant="outline" size="sm" onClick={() => useStore.getState().openVault()}>
            {vault?.exists ? "Unlock" : "Create Vault"}
          </Button>
        </div>
      ) : null}
      <Row label="Lock when idle" hint="Also locks when the computer sleeps.">
        <Choice label="Lock when idle" value={String(minutes)} options={AUTO_LOCK} onChange={(v) => set((c) => void (c.vault.auto_lock_minutes = Number(v)))} />
      </Row>
      <Row
        label="Unlock with the system keychain"
        hint={keychainError ?? "Stores the Vault key in your login keychain, so Terminax opens unlocked. Anyone logged in as you can then open it."}
        htmlFor={`${id}-kc`}
      >
        <Switch id={`${id}-kc`} disabled={!inTauri || !vault?.unlocked} checked={!!vault?.keychain} onCheckedChange={(v) => void toggleKeychain(v)} />
      </Row>
      <Row label="Restore my workspace on restart" hint="Tabs, splits and File Panels come back after unlock; remote Panes wait for Reconnect. Kept in the Vault. Burner Panes are never kept. Off forgets what was saved." htmlFor={`${id}-ws`}>
        <Switch id={`${id}-ws`} checked={restoreOn} onCheckedChange={setRestore} />
      </Row>
      {vault?.unlocked && <ChangePassword />}
    </Section>
  );
}

function Keyboard() {
  return (
    <Section id="s-keys" title="Keyboard" intro="Ctrl+C, Ctrl+D and other plain control keys always go to the shell.">
      <table className="w-full border-collapse">
        <thead>
          <tr className="text-left text-muted-foreground">
            <th scope="col" className="border-b border-border py-[var(--space-xs)] font-normal">
              Action
            </th>
            <th scope="col" className="border-b border-border py-[var(--space-xs)] text-right font-normal">
              Keys
            </th>
          </tr>
        </thead>
        <tbody>
          {SHORTCUTS.map((s) => (
            <tr key={s.keys}>
              <td className="border-b border-border py-[var(--space-xs)] text-foreground">{s.label}</td>
              <td className="border-b border-border py-[var(--space-xs)] text-right">
                <kbd className="font-mono text-xs text-[var(--color-ink-2)]">{s.keys}</kbd>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </Section>
  );
}

export function Settings() {
  const warning = useStore((s) => s.configWarning);
  return (
    <div className="h-full overflow-y-auto">
      <div className="mx-auto grid max-w-[52rem] gap-[var(--space-xl)] px-[var(--space-lg)] py-[var(--space-xl)]">
        <h1 className="text-[length:var(--text-display)] font-semibold tracking-[var(--tracking-display)] text-foreground">Settings</h1>
        {warning && (
          <div role="alert" className="rounded-[var(--radius-card)] border border-[var(--color-error)] p-[var(--space-md)] text-foreground">
            {warning}
          </div>
        )}
        <Appearance />
        <Terminal />
        <Shell />
        <Editor />
        <VaultSettings />
        <Keyboard />
      </div>
    </div>
  );
}
