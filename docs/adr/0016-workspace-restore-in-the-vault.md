# Workspace restore is kept in the Vault, and remote Panes come back disconnected

On restart Terminax restores the Tabs, their split layout and Pane sizes, which Profile each Pane had, whether its File Panel was open and on which folder, and the local shells' last folders. It is on by default and can be turned off in Settings. Because a layout names Profiles and folders, it is stored in the Vault next to the Profiles (ADR 0004), so it can only be restored after unlock. Local shells start at once in their last folder. Remote Panes come back showing their Profile and one "Reconnect" button (Enter). A Tab with several of them offers "Reconnect all". Nothing logs in automatically, because a restore that opened many logins at once would ask many questions in a row, or try a saved password against a host that changed. Burner Sessions are never saved (ADR 0015), and neither is scrollback: what a terminal showed stays out of the Vault. A local shell's last folder comes from its own output (OSC 7), so a network path (`\\server\share`, `//server/share`) is never kept or used as a start folder: on Windows, merely opening one sends the user's credentials to that server. The layout is saved shortly after it changes and when the app quits, so a crash loses at most a few seconds.

## Consequences

- `Store` gains a `workspace` field with a serde default, so a Vault from before M5 opens with an empty workspace.
- A Profile deleted while the app was closed leaves its Pane as "This Profile no longer exists", with a Close button.
