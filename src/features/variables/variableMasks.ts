import { useSyncExternalStore } from "react";
import type { VariableTarget } from "@/features/types";

// This device preference never travels with variable values, including exports.
// Only look up preferences for keys actually rendered by the webview.
const masks = new Map<string, boolean | undefined>();
const listeners = new Set<() => void>();
let snapshot = { isMasked, setMasked };
function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

function preference(target: VariableTarget, key: string) {
  const id =
    target.scope === "environment"
      ? target.environmentId
      : target.scope === "collection"
        ? target.collectionId
        : null;
  return "variable-mask:" + JSON.stringify([target.scope, id, key]);
}

export function isMasked(
  target: VariableTarget,
  key: string,
  fallback: boolean,
) {
  const id = preference(target, key);
  if (!masks.has(id)) {
    try {
      const value = localStorage.getItem(id);
      masks.set(id, value === null ? undefined : value === "true");
    } catch {
      masks.set(id, undefined);
    }
  }
  return masks.get(id) ?? fallback;
}

export function setMasked(
  target: VariableTarget,
  key: string,
  masked: boolean,
) {
  const id = preference(target, key);
  masks.set(id, masked);
  try {
    localStorage.setItem(id, String(masked));
  } catch {
    // When storage is unavailable, the preference lasts for this session.
  }
  snapshot = { isMasked, setMasked };
  for (const listener of listeners) listener();
}

export function useVariableMasks() {
  return useSyncExternalStore(subscribe, () => snapshot);
}
