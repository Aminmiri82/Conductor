import { useCallback, useRef, useState } from "react";
import { api } from "@/lib/tauri";
import type { VariableChange } from "@/features/types";
import { useWorkspaceStore } from "@/features/workspace/workspaceStore";
import type { SaveStatus } from "./SaveState";

// The backend reports when a linked save changes the effective rows,
// for example when removing an override reveals the public default.
export function useSaveVariables() {
  const [status, setStatus] = useState<SaveStatus>("idle");
  const [error, setError] = useState<string>();

  const lastFailure = useRef<string | undefined>(undefined);
  const save = useCallback(async (changes: VariableChange[]) => {
    const store = useWorkspaceStore.getState();
    setStatus("saving");
    setError(undefined);
    try {
      const needsReload = await api.applyVariableChanges(changes);
      if (
        lastFailure.current &&
        useWorkspaceStore.getState().error === lastFailure.current
      )
        store.clearError();
      lastFailure.current = undefined;
      await store.resolveActiveRequest();
      setStatus("saved");
      return { needsReload };
    } catch (error) {
      lastFailure.current = String(error);
      setError(lastFailure.current);
      store.setError(error);
      setStatus("failed");
      return false;
    }
  }, []);

  return { status, setStatus, save, error };
}
