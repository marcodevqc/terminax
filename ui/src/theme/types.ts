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
  appearance: { theme: string; accent: string | null; density: Density };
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
  };
  shell: ShellSpec;
  vault: { auto_lock_minutes: number };
};

export const DEFAULT_CONFIG: Config = {
  appearance: { theme: "graphite", accent: null, density: "comfortable" },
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
  },
  shell: { program: null, args: [], cwd: null },
  vault: { auto_lock_minutes: 15 },
};
