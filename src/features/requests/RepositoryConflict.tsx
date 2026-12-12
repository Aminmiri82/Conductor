import { AlertTriangle } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from "@/components/ui/dialog";
import type { RequestDetail } from "@/features/types";
import { getDraft } from "@/features/workspace/draftStore";
import { resolveRepositoryConflict } from "@/features/workspace/repositoryWorkspace";
import {
  normalizeRequestParams,
  useWorkspaceStore,
} from "@/features/workspace/workspaceStore";
import { api } from "@/lib/tauri";

const fields = [
  ["name", "Name"],
  ["method", "Method"],
  ["url", "URL"],
  ["query", "Query"],
  ["pathParams", "Path parameters"],
  ["headers", "Headers"],
  ["auth", "Authentication"],
  ["body", "Body"],
  ["preRequestScript", "Pre-request script"],
  ["testScript", "Test script"],
] as const;

export default function RepositoryConflict({
  requestId,
  revision,
}: {
  requestId: string;
  revision: string | null;
}) {
  const saving = useWorkspaceStore((state) => state.saving);
  const [comparison, setComparison] = useState<{
    draft: RequestDetail;
    disk: RequestDetail;
  }>();
  const [loading, setLoading] = useState(false);
  const removed = revision === null;
  async function compare() {
    const draft = getDraft(requestId);
    if (!draft) return;
    setLoading(true);
    try {
      const disk = normalizeRequestParams(await api.getRequest(requestId));
      if (
        disk.repositoryRevision !== revision ||
        getDraft(requestId) !== draft
      ) {
        await useWorkspaceStore.getState().refreshRepositories();
        return;
      }
      setComparison({ draft, disk });
    } catch (error) {
      useWorkspaceStore.getState().setError(error);
    } finally {
      setLoading(false);
    }
  }
  const actions = (
    <div className="flex flex-wrap justify-end gap-2">
      <Button
        size="sm"
        variant="ghost"
        disabled={saving}
        onClick={() => void resolveRepositoryConflict("reload")}
      >
        {removed ? "Discard draft" : "Reload from repository"}
      </Button>
      <Button
        size="sm"
        variant="outline"
        disabled={saving}
        onClick={() => void resolveRepositoryConflict("save-as-new")}
      >
        {removed ? "Save as new request" : "Save draft as copy"}
      </Button>
      {comparison && (
        <Button
          size="sm"
          variant="destructive"
          disabled={saving}
          onClick={() => void resolveRepositoryConflict("keep")}
        >
          Overwrite repository version
        </Button>
      )}
    </div>
  );
  return (
    <div className="flex flex-wrap items-center justify-between gap-2 border-b border-amber-400/20 bg-amber-400/10 px-4 py-2 text-xs text-amber-200">
      <span role="status" className="flex items-center gap-2">
        <AlertTriangle aria-hidden className="size-4 shrink-0" />
        {removed
          ? "Removed from the repository. Your draft is still open."
          : "The repository version changed. Your draft is still open."}
      </span>
      {removed ? (
        actions
      ) : (
        <Button
          size="sm"
          variant="outline"
          disabled={loading || saving}
          onClick={() => void compare()}
        >
          {loading ? "Loading…" : "Compare changes"}
        </Button>
      )}
      {comparison && (
        <Dialog
          open
          onOpenChange={(open) => {
            if (!open && !saving) setComparison(undefined);
          }}
        >
          <DialogContent className="max-h-[90vh] grid-cols-[minmax(0,1fr)] overflow-y-auto sm:max-w-3xl">
            <DialogTitle>Compare request changes</DialogTitle>
            <DialogDescription>
              Reload discards your draft. Saving a copy adds a request at the
              collection root. Overwrite replaces the file entry. Expand a field
              to view its raw contents, which may contain credentials.
            </DialogDescription>
            <div className="divide-y divide-[var(--app-line)] text-xs">
              {fields.map(([key, label]) => {
                const values = [
                  comparison.draft[key],
                  comparison.disk[key],
                ].map((value) =>
                  typeof value === "string"
                    ? value
                    : JSON.stringify(value, null, 2),
                );
                if (values[0] === values[1]) return null;
                return (
                  <details
                    key={key}
                    open={key === "name" || key === "method"}
                    className="py-2"
                  >
                    <summary className="cursor-pointer text-sm font-medium hover:text-primary">
                      {label}
                    </summary>
                    <div className="mt-2 grid grid-cols-2 gap-3">
                      {values.map((value, index) => (
                        <div key={index} className="min-w-0">
                          <span className="text-muted-foreground">
                            {index ? "Repository" : "Your draft"}
                          </span>
                          <pre className="app-mono app-scroll mt-1 max-h-52 overflow-auto rounded-md bg-muted p-3 whitespace-pre-wrap select-text wrap-anywhere">
                            {value}
                          </pre>
                        </div>
                      ))}
                    </div>
                  </details>
                );
              })}
            </div>
            {actions}
          </DialogContent>
        </Dialog>
      )}
    </div>
  );
}
