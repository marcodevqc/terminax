# VNC through an in-house RFB client

MobaXterm opens VNC in a Tab. RFB (RFC 6143) is small: a version handshake, a security type, pixel format negotiation, and framebuffer updates in a handful of encodings. The Rust crates for it were either unmaintained, tied to their own socket handling (so no Proxy Routes), or pulled in a GUI toolkit. Terminax implements the client side itself, as it did Telnet (ADR 0011): versions 3.3 to 3.8; security None and VNC Authentication (DES challenge, the password asked for or taken from the Vault); 32-bit true colour; Raw, CopyRect, RRE, Hextile, Tight and ZRLE, plus DesktopSize. It runs over the dial seam, so Jump Hosts, SOCKS5 and Tor apply, and its decoders are fuzzed (`fuzz/fuzz_targets/vnc.rs`). Every decoder is bounded: no update may paint more than four desktops of pixels, rectangles are clipped to the desktop, a desktop over 16384 pixels a side or 32 Mi pixels is refused, and clipboard text is capped. Frames reach the Pane the same way as RDP's (ADR 0020), one acknowledged batch at a time. VNC is not encrypted: the Pane warns before connecting, as for Telnet and FTP, unless the Profile says not to, and suggests a Jump Host so the traffic travels inside SSH. We rejected the VeNCrypt and RealVNC/Apple security types for now (each a separate TLS or Diffie-Hellman scheme with little use outside one vendor).

## Consequences

- Servers that offer only VeNCrypt or vendor security types are refused, naming the types offered; TigerVNC and x11vnc can be set to VNC Authentication.
- The keyboard goes as X keysyms from the DOM key, so layouts follow the local keyboard.
- Interop runs against TigerVNC in CI (`scripts/conformance/desktop-interop.sh`).
