// Highlight rules and triggers in the UI (M6-04): the lists from the Vault, the rules a Pane
// uses, and what a trigger does when it fires.

import { create } from "zustand";
import { isPermissionGranted, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";
import { inTauri, rulesList, rulesSave } from "@/lib/ipc";
import { getHost } from "@/terminal/host";
import { useStore } from "@/store";
import { applies, BUILTIN, type Action, type Rules, type Trigger } from "./model";
import type { PaneSet } from "./pane";

type Ask = { paneId: string; trigger: Trigger; profile: string; line: string };

type RulesState = {
  /** null while the Vault is locked; the built-in set works without it. */
  rules: Rules | null;
  error: string | null;
  /** Rules turned off for this run because they took too long. */
  slow: string[];
  /** A "send text" trigger waiting for the first yes on this Profile. */
  asking: Ask | null;
  save: (rules: Rules) => Promise<boolean>;
};

export const useRules = create<RulesState>((set) => ({
  rules: null,
  error: null,
  slow: [],
  asking: null,
  async save(rules) {
    try {
      await rulesSave(rules);
      set({ rules, error: null });
      return true;
    } catch (e) {
      set({ error: String(e) });
      return false;
    }
  },
}));

export const markSlow = (id: string) => useRules.setState((s) => ({ slow: [...s.slow, id] }));

const NONE: PaneSet = { highlights: [], triggers: [] };
let memo: { key: unknown[]; set: PaneSet } = { key: [], set: NONE };

/** The rules a Pane uses: the built-in set when it is on, then the saved ones for its Profile. */
export function paneSet(paneId: string): PaneSet {
  const rules = useRules.getState().rules;
  const s = useStore.getState();
  const builtin = s.config.terminal.builtin_highlights;
  const profile = s.paneProfiles[paneId]?.id ?? null;
  const key = [rules, builtin, profile];
  if (key.every((k, i) => k === memo.key[i])) return memo.set;
  const set = { highlights: [...(builtin ? BUILTIN : []), ...applies(rules?.highlights ?? [], profile)], triggers: applies(rules?.triggers ?? [], profile) };
  memo = { key, set };
  return set;
}

/** One firing per trigger per Pane a second at most: a trigger whose text makes output that
 * matches it again cannot loop, and a flood cannot fill the screen with notifications. */
const COOL_MS = 1000;
const last = new Map<string, number>();
/** "Send text" refused on a Profile, until the app restarts. */
const refused = new Set<string>();

export function fireTrigger(paneId: string, t: Trigger, line: string, bell: () => void) {
  const k = `${paneId}\0${t.id}`;
  const now = Date.now();
  if ((last.get(k) ?? -Infinity) > now - COOL_MS) return;
  last.set(k, now);
  const a = t.action;
  if (a.kind === "bell") return bell();
  const s = useStore.getState();
  const burner = !!s.paneOpts[paneId]?.burner;
  // A Burner Pane's output never goes to the system's notification history.
  if (a.kind === "notify") return void (document.hasFocus() ? undefined : notify(t.name, burner ? "" : line));
  if (burner) return; // never types into a Burner Session
  const profile = s.paneProfiles[paneId]?.id ?? "";
  if (refused.has(`${t.id}\0${profile}`)) return;
  if (t.allowed.includes(profile)) return send(paneId, a);
  if (!useRules.getState().asking) useRules.setState({ asking: { paneId, trigger: t, profile, line } });
}

function send(paneId: string, a: Extract<Action, { kind: "send" }>) {
  // This Pane only, even while Broadcast Input is on: the output that fired it was this Pane's.
  getHost(paneId)?.paste(a.text, false, { enter: a.enter, solo: true, auto: true });
}

/** The answer to `asking`: yes is remembered in the Vault for that Profile. */
export async function answer(allow: boolean) {
  const { asking, rules, save } = useRules.getState();
  useRules.setState({ asking: null });
  if (!asking) return;
  const { trigger: t, profile, paneId } = asking;
  if (!allow || !rules) return void refused.add(`${t.id}\0${profile}`);
  const next = { ...rules, triggers: rules.triggers.map((x) => (x.id === t.id ? { ...x, allowed: [...new Set([...x.allowed, profile])] } : x)) };
  if ((await save(next)) && t.action.kind === "send" && !useStore.getState().paneOpts[paneId]?.burner) send(paneId, t.action);
}

async function notify(title: string, body: string) {
  if (!inTauri) return;
  let ok = await isPermissionGranted();
  if (!ok) ok = (await requestPermission()) === "granted";
  if (ok) sendNotification({ title: plain(title), body: plain(body.slice(0, 200)) });
}

/** Text a notification server shows as text: no controls or bidi overrides, and no markup
 * (some Linux servers read a little HTML in the body). */
export const plain = (s: string) =>
  s
    .replace(/[\x00-\x1f\x7f-\x9f\u200e\u200f\u202a-\u202e\u2066-\u2069]/g, "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");

/** Load on unlock, forget on lock. */
export function startRules() {
  useStore.subscribe((s, prev) => {
    const open = !!s.vault?.unlocked;
    if (open === !!prev.vault?.unlocked) return;
    if (!open) return useRules.setState({ rules: null, asking: null });
    rulesList()
      .then((rules) => useRules.setState({ rules, error: null }))
      .catch((e) => useRules.setState({ error: String(e) }));
  });
}
