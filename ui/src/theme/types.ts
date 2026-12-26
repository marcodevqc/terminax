// Mirrors terminax-core's Theme and Config (serde, snake_case).

export type Theme = {
  id: string;
  name: string;
  dark: boolean;
  foreground: string;
  background: string;
  cursor: string;
  selection: string;
  ansi: string[];
  accent?: string | null;
  builtin?: boolean;
};

export type CursorStyle = "block" | "bar" | "underline";
export type Bell = "none" | "visual" | "sound";
export type RightClick = "menu" | "paste" | "select-word";
export type Renderer = "auto" | "webgl" | "dom";
export type Density = "compact" | "comfortable";

export type ShellSpec = { program: string | null; args: string[]; cwd: string | null };

export type Config = {
  appearance: { theme: string; accent: string | null; density: Density; snippet_bar: boolean };
  terminal: {
    font_family: string;
    font_size: number;
    line_height: number;
    ligatures: boolean;
    cursor_style: CursorStyle;
    cursor_blink: boolean;
    scrollback: number;
    bell: Bell;
    copy_on_select: boolean;
    right_click: RightClick;
    renderer: Renderer;
    server_stats: boolean;
    builtin_highlights: boolean;
    x11_display: string;
  };
  shell: ShellSpec;
  vault: { auto_lock_minutes: number; restore_workspace: boolean };
  files: { panel_width: number; show_hidden: boolean; download_dir: string | null; transfers_per_session: number; editor: string; editor_args: string[] };
  /** Rebound shortcuts by id; "" clears one (M6-09). */
  keys: { bindings: Record<string, string> };
};

export const DEFAULT_CONFIG: Config = {
  appearance: { theme: "graphite", accent: null, density: "comfortable", snippet_bar: false },
  terminal: {
    font_family: "JetBrains Mono",
    font_size: 14,
    line_height: 1.2,
    ligatures: true,
    cursor_style: "block",
    cursor_blink: true,
    scrollback: 10000,
    bell: "visual",
    copy_on_select: false,
    right_click: "menu",
    renderer: "auto",
    server_stats: true,
    builtin_highlights: false,
    x11_display: "",
  },
  shell: { program: null, args: [], cwd: null },
  vault: { auto_lock_minutes: 15, restore_workspace: true },
  files: { panel_width: 380, show_hidden: false, download_dir: null, transfers_per_session: 3, editor: "", editor_args: [] },
  keys: { bindings: {} },
};
