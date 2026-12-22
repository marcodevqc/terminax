import { readText, writeText } from "@tauri-apps/plugin-clipboard-manager";
import { inTauri } from "./ipc";

export async function readClipboard(): Promise<string> {
  try {
    return inTauri ? await readText() : await navigator.clipboard.readText();
  } catch {
    return ""; // empty or non-text clipboard
  }
}

export async function writeClipboard(text: string): Promise<void> {
  if (!text) return;
  await (inTauri ? writeText(text) : navigator.clipboard.writeText(text));
}
