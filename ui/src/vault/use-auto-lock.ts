import { useEffect } from "react";
import { useStore } from "@/store";

const TICK_MS = 15_000;

/**
 * Lock the Vault after the idle time in Settings, and after the computer sleeps. Sleep is seen
 * as a gap between timer ticks far longer than the tick itself: timers do not run while asleep.
 */
export function useAutoLock() {
  useEffect(() => {
    let lastInput = Date.now();
    let lastTick = Date.now();
    const touch = () => (lastInput = Date.now());
    const events = ["keydown", "pointerdown", "wheel"] as const;
    events.forEach((e) => window.addEventListener(e, touch, { capture: true, passive: true }));
    const timer = window.setInterval(() => {
      const now = Date.now();
      const slept = now - lastTick > TICK_MS * 4;
      lastTick = now;
      const s = useStore.getState();
      // Not gated on the cached `unlocked` flag: locking an already locked Vault is harmless.
      if (!s.vault?.exists) return;
      const idleMs = s.config.vault.auto_lock_minutes * 60_000;
      if (slept || (idleMs > 0 && now - lastInput >= idleMs)) void s.lockVault();
    }, TICK_MS);
    return () => {
      window.clearInterval(timer);
      events.forEach((e) => window.removeEventListener(e, touch, { capture: true }));
    };
  }, []);
}
