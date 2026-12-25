// RDP and VNC Sessions (desktop_cmd.rs). Frames arrive raw: an 8-byte header (x, y, w, h as
// little-endian u16) then RGBA rows; the rest as JSON. The browser preview draws a fake desktop.

import { Channel, invoke } from "@tauri-apps/api/core";
import { inTauri, type OpenOpts, type SshPrompt, type TorProgress } from "@/lib/ipc";

/** desktop.rs `Input`. */
export type DesktopInput =
  | { kind: "key"; code: string; key: string; down: boolean }
  | { kind: "text"; text: string }
  | { kind: "move"; x: number; y: number }
  | { kind: "button"; button: number; down: boolean }
  /** RDP units, 120 per notch; positive is up or right. */
  | { kind: "wheel"; vertical: boolean; units: number }
  | { kind: "resize"; w: number; h: number }
  | { kind: "clipboard"; text: string }
  | { kind: "ctrl-alt-del" }
  | { kind: "release-all" };

export type DesktopCallbacks = {
  onFrame: (x: number, y: number, w: number, h: number, rgba: Uint8ClampedArray<ArrayBuffer>) => void;
  /** A batch of frames is drawn: acknowledge it for the next to come. */
  onDone: () => void;
  onResize: (w: number, h: number) => void;
  onClipboard: (text: string) => void;
  /** The Session ended: `why` is null when it ended cleanly. */
  onEnd: (why: string | null) => void;
  onAuthenticating: () => void;
  onPrompt: (id: number, prompt: SshPrompt) => void;
  onTor?: (t: TorProgress) => void;
};

export type DesktopOpened = { id: number; width: number; height: number; name: string };

type Message =
  | ArrayBuffer
  | { status: string }
  | { prompt: { id: number; prompt: SshPrompt } }
  | { tor: TorProgress }
  | { resize: { w: number; h: number } }
  | { done: true }
  | { bell: true }
  | { clipboard: string }
  | { end: string | null };

/** Splits a raw frame message; null when it is too short to hold its own header. */
export function parseFrame(buf: ArrayBuffer): { x: number; y: number; w: number; h: number; rgba: Uint8ClampedArray<ArrayBuffer> } | null {
  if (buf.byteLength < 8) return null;
  const v = new DataView(buf);
  const [x, y, w, h] = [0, 2, 4, 6].map((o) => v.getUint16(o, true)) as [number, number, number, number];
  if (buf.byteLength !== 8 + w * h * 4 || !w || !h) return null;
  return { x, y, w, h, rgba: new Uint8ClampedArray(buf, 8) };
}

export async function desktopOpen(p: { id: string; host: string; port: number }, acceptPlain: boolean, width: number, height: number, cb: DesktopCallbacks, opts: OpenOpts = {}): Promise<DesktopOpened> {
  if (!inTauri) return demo.open(width, height, cb);
  const ch = new Channel<Message>();
  ch.onmessage = (m) => {
    if (m instanceof ArrayBuffer) {
      const f = parseFrame(m);
      if (f) cb.onFrame(f.x, f.y, f.w, f.h, f.rgba);
    } else if ("done" in m) cb.onDone();
    else if ("resize" in m) cb.onResize(m.resize.w, m.resize.h);
    else if ("clipboard" in m) cb.onClipboard(m.clipboard);
    else if ("end" in m) cb.onEnd(m.end);
    else if ("prompt" in m) cb.onPrompt(m.prompt.id, m.prompt.prompt);
    else if ("tor" in m) cb.onTor?.(m.tor);
    else if ("status" in m) cb.onAuthenticating();
  };
  return invoke<DesktopOpened>("desktop_open", { profileId: p.id, host: p.host, port: p.port, acceptPlain, width, height, opts, onEvent: ch });
}

export const desktopInput = (id: number, input: DesktopInput) => (inTauri ? invoke<void>("desktop_input", { id, input }) : demo.input(id, input));
export const desktopAck = (id: number) => (inTauri ? invoke<void>("desktop_ack", { id }) : Promise.resolve());

// shortcut: browser-preview desktop. A painted window and a dot where it is clicked; no keys.
/** A desktop with a window and the pointer drawn where it is, so the Pane can be reviewed. */
const demo = (() => {
  const live = new Map<number, { cb: DesktopCallbacks; w: number; h: number; x: number; y: number }>();
  let next = 1000;
  const fill = (w: number, h: number, at: (x: number, y: number) => [number, number, number]) => {
    const px = new Uint8ClampedArray(new ArrayBuffer(w * h * 4));
    for (let y = 0; y < h; y++)
      for (let x = 0; x < w; x++) {
        const [r, g, b] = at(x, y);
        px.set([r, g, b, 255], (y * w + x) * 4);
      }
    return px;
  };
  const paint = (s: { cb: DesktopCallbacks; w: number; h: number }) => {
    const { w, h } = s;
    const win = { x: Math.round(w * 0.18), y: Math.round(h * 0.16), w: Math.round(w * 0.5), h: Math.round(h * 0.5) };
    s.cb.onFrame(0, 0, w, h, fill(w, h, (x, y) => {
      if (y >= h - 36) return [28, 32, 38];
      const inWin = x >= win.x && x < win.x + win.w && y >= win.y && y < win.y + win.h;
      if (inWin) return y < win.y + 28 ? [52, 58, 68] : [236, 238, 241];
      return [24 + (y * 30) / h, 70 + (x * 40) / w, 96 + (y * 40) / h];
    }));
    s.cb.onDone();
  };
  return {
    async open(w: number, h: number, cb: DesktopCallbacks): Promise<DesktopOpened> {
      await new Promise((r) => setTimeout(r, 500));
      cb.onAuthenticating();
      await new Promise((r) => setTimeout(r, 400));
      const id = ++next;
      const s = { cb, w: Math.max(200, w & ~1), h: Math.max(200, h), x: 0, y: 0 };
      live.set(id, s);
      setTimeout(() => paint(s), 0);
      return { id, width: s.w, height: s.h, name: "Preview desktop" };
    },
    async input(id: number, i: DesktopInput) {
      const s = live.get(id);
      if (!s) throw new Error("That Session has ended");
      if (i.kind === "resize") {
        s.w = Math.max(200, i.w & ~1);
        s.h = Math.max(200, i.h);
        s.cb.onResize(s.w, s.h);
        paint(s);
      } else if (i.kind === "move") {
        [s.x, s.y] = [i.x, i.y];
      } else if (i.kind === "button" && i.down) {
        // A dot where it was clicked: the pointer's position reached the desktop.
        const [x, y] = [Math.min(Math.max(0, s.x - 4), s.w - 8), Math.min(Math.max(0, s.y - 4), s.h - 8)];
        s.cb.onFrame(x, y, 8, 8, fill(8, 8, () => [255, 196, 0]));
        s.cb.onDone();
      }
    },
  };
})();
