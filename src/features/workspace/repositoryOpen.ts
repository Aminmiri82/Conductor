import type { RepositoryOpen } from "@/bindings";
import { api } from "@/lib/tauri";
import { mayDiscardDrafts } from "./discardDrafts";
import {
  remapEnvironment,
  showCollection,
  useWorkspaceStore,
  waitForRepositoryRefresh,
} from "./workspaceStore";

export async function openRepository(root: string, action: RepositoryOpen) {
  const get = useWorkspaceStore.getState;
  const approved = await mayDiscardDrafts(get, {
    copySource: action.kind === "copy" ? action.source : null,
  });
  if (!approved) return;
  await waitForRepositoryRefresh();
  const opened = await api.openRepository(root, action);
  if ("source" in action) remapEnvironment(opened, action.source);
  const switched = await showCollection(opened, approved);
  await get().loadEnvironments();
  // Creation can finish while a new draft keeps the old collection selected.
  if (action.kind !== "open" || switched) return opened.collectionId;
}
