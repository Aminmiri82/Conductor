import type { VariableTarget } from "@/features/types";

export type SettingsDestination =
  | { tab: "collections" }
  | { tab: "variables"; target: VariableTarget };

export function openSettings(detail: SettingsDestination) {
  window.dispatchEvent(new CustomEvent("conductor:open-settings", { detail }));
}
