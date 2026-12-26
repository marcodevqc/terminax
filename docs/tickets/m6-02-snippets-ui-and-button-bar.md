# M6-02 Snippets in the UI and the button bar

**Status:** done (2026-12-25); still open: component tests for the Snippet form (model and validation tests only)

**Blocked by:** M6-01

- A Snippets manager (list, edit, tag filter, scope picker) in the Vault Tab, and "New Snippet from selection" in the terminal's context menu.
- The palette lists Snippets for the active Pane's Profile and global ones; running one with variables opens a small form, keyboard-complete.
- A button bar under the Tab strip, off by default, shows pinned Snippets for the active Pane; it can be reordered by drag and keyboard, and hides when empty.
- When Broadcast Input is on, a Snippet can go to the Broadcast Panes; a multi-line one asks first, like a paste.

## Acceptance
- Component tests for the form (required variables, defaults) and the bar's ordering.
- Screen-reader labels on every bar button; the bar works without a mouse.
