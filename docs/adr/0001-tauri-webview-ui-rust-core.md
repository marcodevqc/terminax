# Tauri v2 webview UI over a pure-Rust protocol core

The UI is Tauri v2 with React, Tailwind v4 and shadcn/ui, rendered in the system webview. All protocol, PTY and vault code lives in Rust behind Tauri commands and channels. We chose this over a native Rust GUI (gpui, iced or egui) because visual polish is the product's main selling point, and web tooling gets there far faster. A webview also leaves the door open for Android later.

## Considered Options

- **Native Rust GUI (gpui, iced, egui)**: lower memory use and no webview, but theming, animation and component polish would cost months.
- **Electron (as Tabby uses)**: a heavier runtime, and we would still write the protocol code ourselves.
