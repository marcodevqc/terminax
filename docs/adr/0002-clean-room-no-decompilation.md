# Clean-room build on open-source crates, no decompiling proprietary clients

Terminax never decompiles or ports code from closed-source clients such as MobaXterm or Termius, because the result would infringe their copyright and could take the project down. We build on open-source Rust crates (`russh`, `russh-sftp`, `suppaftp`, `portable-pty`) and on public protocol RFCs. Open-source clients (PuTTY under MIT, Termux under GPLv3) may be read for reference under their licenses.
