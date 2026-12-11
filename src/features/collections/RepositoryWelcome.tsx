import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { openSettings } from "@/features/shell/openSettings";
import {
  useActiveEnvironment,
  useWorkspaceStore,
} from "@/features/workspace/workspaceStore";
import { flushVariableEdits } from "@/features/variables/autosave";
import { api } from "@/lib/tauri";
import type { CollectionSummary } from "@/features/types";

export default function RepositoryWelcome({
  collection,
}: {
  collection: CollectionSummary;
}) {
  const environments = useWorkspaceStore((state) => state.environments);
  const active = useActiveEnvironment(collection.id);
  const version = useWorkspaceStore((state) =>
    state.repositoryCollectionVersions.get(collection.id),
  );
  const [missing, setMissing] = useState<
    Awaited<ReturnType<typeof api.missingRepositoryValues>>
  >({});
  const select = useWorkspaceStore((state) => state.selectEnvironment);
  const hasRequests = useWorkspaceStore((state) => state.tree.length > 0);
  const create = useWorkspaceStore((state) => state.createRequestIn);
  useEffect(() => {
    let current = true;
    let generation = 0;
    async function load() {
      const currentLoad = ++generation;
      if (!(await flushVariableEdits()) || !current) return;
      await api.missingRepositoryValues(collection.id).then(
        (result) => {
          if (current && currentLoad === generation) setMissing(result);
        },
        (error) => {
          if (current) useWorkspaceStore.getState().setError(error);
        },
      );
    }
    void load();
    window.addEventListener("conductor:variables-closed", load);
    return () => {
      current = false;
      window.removeEventListener("conductor:variables-closed", load);
    };
  }, [collection.id, version, environments]);
  const choices = environments.filter(
    (environment) => environment.collectionId === collection.id,
  );
  return (
    <div className="max-h-full w-full max-w-lg overflow-auto p-6 text-xs text-[var(--app-dim)]">
      <h2 className="text-base font-semibold text-[var(--app-text)] wrap-anywhere">
        {collection.name}
      </h2>
      <p className="mt-1 mb-5 select-text wrap-anywhere">
        {collection.repository?.root}/.conductor
      </p>
      {choices.length > 0 && (
        <p className="mb-2">
          Choose an environment for your requests. Private values stay on this
          device.
        </p>
      )}
      <div className="divide-y divide-[var(--app-line)]">
        {[null, ...choices].map((environment) => {
          const id = environment?.id ?? collection.id;
          const count = missing[id] ?? 0;
          if (!environment && !count) return null;
          return (
            <div key={id} className="flex flex-wrap items-center gap-2 py-2">
              <div className="min-w-0 flex-1">
                <div className="font-medium text-[var(--app-text)] wrap-anywhere">
                  {environment?.name ?? "Collection"}
                </div>
                {environment
                  ? environment.privateFile
                    ? "Private"
                    : "Public"
                  : null}
                {count > 0 && (
                  <span className="text-amber-300">
                    {environment ? " · " : ""}
                    {count} required {count === 1 ? "value" : "values"} missing
                  </span>
                )}
              </div>
              {count > 0 && (
                <Button
                  variant="outline"
                  size="sm"
                  onClick={() =>
                    openSettings({
                      tab: "variables",
                      target: environment
                        ? { scope: "environment", environmentId: id }
                        : { scope: "collection", collectionId: id },
                    })
                  }
                >
                  Set up values
                </Button>
              )}
              {environment && (
                <Button
                  size="sm"
                  variant="ghost"
                  aria-label={`Use ${environment.name}`}
                  disabled={active?.id === id}
                  onClick={() => void select(collection.id, id)}
                >
                  {active?.id === id ? "Active" : "Use"}
                </Button>
              )}
            </div>
          );
        })}
      </div>
      <div className="mt-5 flex flex-wrap items-center justify-between gap-2">
        {hasRequests ? (
          <span>Choose a request from the sidebar to start.</span>
        ) : (
          <Button size="sm" onClick={() => void create(null, 0)}>
            Create first request
          </Button>
        )}
        <Button
          variant="ghost"
          size="sm"
          onClick={() => openSettings({ tab: "collections" })}
        >
          Manage storage
        </Button>
      </div>
    </div>
  );
}
