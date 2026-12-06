import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";

export interface Cooldown {
  endsAtMs: number;
  totalMs: number;
}

/** Live Pixel Trigger cooldown, or null while none is running. */
export function useCooldown(active: boolean): Cooldown | null {
  const [cooldown, setCooldown] = useState<Cooldown | null>(null);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let disposed = false;
    listen<Cooldown | null>("pixel-trigger-cooldown", (event) => {
      setCooldown(event.payload);
    })
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch(() => undefined);
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  return active ? cooldown : null;
}

/** Whole seconds left (rounded up), re-evaluated about five times a second. */
export function useSecondsLeft(cooldown: Cooldown | null): number | null {
  const [now, setNow] = useState(() => Date.now());

  useEffect(() => {
    if (!cooldown) return;
    const id = setInterval(() => setNow(Date.now()), 200);
    return () => clearInterval(id);
  }, [cooldown]);

  if (!cooldown) return null;
  const left = Math.ceil((cooldown.endsAtMs - now) / 1000);
  return left > 0 ? left : null;
}

export function formatCountdown(seconds: number): string {
  const m = Math.floor(seconds / 60);
  const s = seconds % 60;
  return `${m}:${String(s).padStart(2, "0")}`;
}
