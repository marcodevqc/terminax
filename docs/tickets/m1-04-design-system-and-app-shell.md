# M1-04 Design system and app shell

**Status:** done (2026-12-22)

**Blocked by:** M1-01

Run the Hallmark design skill for direction (graphite base with one accent), then build the design system:
- tokens (primitive → semantic → component) as Tailwind v4 `@theme` CSS variables: color, type scale, spacing, radius, elevation, motion durations and easings;
- a custom title bar (frameless window with drag region, Windows snap layouts kept, native-feeling controls on each system);
- a sidebar placeholder, the tab strip area, and a status bar.

Bundle JetBrains Mono and Geist Mono (Nerd Font patched) for the terminal, and choose a non-default UI typeface.

Motion: every transition has a purpose and honors `prefers-reduced-motion`. Use the `animate` skill to build transitions and `review-animations` to check them.

## Acceptance
- Screenshots at 1280×800 and 1920×1080 on both systems pass an impeccable critique pass.
- Text contrast is WCAG AA or better; every control has a visible focus state and works with the keyboard.
- No Inter or system-font default, and no purple-blue gradients.
