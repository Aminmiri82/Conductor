import { useEffect, useRef } from "react";
import { events } from "@/bindings";
import { api } from "@/lib/tauri";
import { refreshAfterAction, useWorkspaceStore } from "./workspaceStore";

// Serialize registration across rapid collection switches and React remounts.
let registration = Promise.resolve();

function watch(id: string | null) {
  registration = registration
    .then(async () => {
      await api.watchFolder(id);
    })
    .catch((error) => {
      useWorkspaceStore
        .getState()
        .setError(
          `Live folder updates unavailable. Refresh manually. ${error}`,
        );
    });
  return registration;
}

export function useFolderUpdates() {
  const linked = useWorkspaceStore(
    (s) => s.collectionsLoaded && s.collections.some((c) => c.repository),
  );
  const id = useWorkspaceStore((s) => s.activeCollectionId);
  const link = useWorkspaceStore(
    (s) => s.collections.find((c) => c.id === s.activeCollectionId)?.repository,
  );
  const root = link?.root;
  const cached = link?.usingCache;
  const initial = useRef(true);
  useEffect(() => {
    if (!linked) return;
    const refresh = () =>
      void useWorkspaceStore.getState().refreshRepositories();
    window.addEventListener("focus", refresh);
    return () => window.removeEventListener("focus", refresh);
  }, [linked]);

  useEffect(() => {
    if (!linked) {
      initial.current = true;
      return;
    }
    let disposed = false;
    let unlisten: (() => void) | undefined;
    let pending = false;
    let again = false;
    async function changed(collectionId: string) {
      if (disposed || collectionId !== id) return;
      if (pending) {
        again = true;
        return;
      }
      pending = true;
      do {
        again = false;
        await refreshAfterAction(collectionId);
      } while (again && !disposed);
      pending = false;
    }
    const start = async () => {
      if (id && root) {
        try {
          const stop = await events.folderChanged.listen(
            ({ payload }) => void changed(payload),
          );
          if (disposed) return stop();
          unlisten = stop;
          await watch(id);
        } catch (error) {
          useWorkspaceStore.getState().setError(error);
        }
      }
      if (disposed) return;
      // Register first so edits during the catch-up scan queue a second pass.
      if (initial.current) {
        initial.current = false;
        await useWorkspaceStore.getState().refreshRepositories();
      } else if (id && root) {
        await changed(id);
      }
    };
    let frame = requestAnimationFrame(() => {
      frame = requestAnimationFrame(() => void start());
    });
    return () => {
      disposed = true;
      cancelAnimationFrame(frame);
      if (unlisten) {
        unlisten();
        void watch(null);
      }
    };
    // Reattach when the folder comes back after being unavailable.
  }, [linked, id, root, cached]);
}
