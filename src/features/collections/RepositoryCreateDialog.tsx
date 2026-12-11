import { LockKeyhole } from "lucide-react";
import { useState } from "react";
import type { RepositoryPublishScope } from "@/bindings";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { useWorkspaceStore } from "@/features/workspace/workspaceStore";
import { api } from "@/lib/tauri";

export default function RepositoryCreateDialog({
  root,
  initial,
  onClose,
}: {
  root: string;
  initial?: { id: string; preview: RepositoryPublishScope[] };
  onClose: () => void;
}) {
  const collections = useWorkspaceStore((state) => state.collections);
  const openRepository = useWorkspaceStore((state) => state.openRepository);
  const [source, setSource] = useState(initial?.id ?? "empty");
  const [link, setLink] = useState(Boolean(initial));
  const [operation, setOperation] = useState<"preview" | "create">();
  const [preview, setPreview] = useState<RepositoryPublishScope[] | undefined>(
    initial?.preview,
  );
  const busy = operation !== undefined;
  const [error, setError] = useState<string>();

  async function review(collectionId: string) {
    setSource(collectionId);
    setPreview(undefined);
    setError(undefined);
    if (collectionId === "empty") return;
    setOperation("preview");
    try {
      setPreview(await api.previewRepositoryPublish(collectionId));
    } catch (error) {
      setError(String(error));
    } finally {
      setOperation(undefined);
    }
  }

  async function create(form: HTMLFormElement) {
    if (busy || (source !== "empty" && !preview)) return;
    const choices = new FormData(form);
    const approved = preview?.map((scope) => {
      const local = new Set(
        choices.getAll(scope.environmentId ?? "collection"),
      );
      return {
        ...scope,
        sharedKeys: [...scope.sharedKeys, ...scope.localByDefault].filter(
          (key) => !local.has(key),
        ),
        secretKeys: [
          ...scope.secretKeys.filter(
            (key) => !scope.localByDefault.includes(key) || local.has(key),
          ),
          ...scope.sharedKeys.filter((key) => local.has(key)),
        ],
      };
    });
    setOperation("create");
    setError(undefined);
    try {
      if (
        await openRepository(
          root,
          true,
          source === "empty" ? null : source,
          approved,
          source !== "empty" && link,
        )
      ) {
        onClose();
      }
    } catch (error) {
      setError(String(error));
    } finally {
      setOperation(undefined);
    }
  }

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !busy) onClose();
      }}
    >
      <DialogContent
        showCloseButton={false}
        className="block overflow-hidden border border-[var(--app-line)] bg-[var(--app-panel)] p-0 text-[var(--app-text)] sm:max-w-lg"
      >
        <form
          className="flex max-h-[calc(100dvh-2rem)] flex-col"
          onSubmit={(event) => {
            event.preventDefault();
            void create(event.currentTarget);
          }}
        >
          <div className="min-h-0 space-y-3 overflow-y-auto p-4 wrap-anywhere">
            <div className="space-y-1">
              <DialogTitle className="text-sm">
                Set up repository collection
              </DialogTitle>
              <DialogDescription className="text-xs text-[var(--app-dim)]">
                <code>{root}/.conductor</code>
              </DialogDescription>
            </div>
            <Select
              value={source}
              onValueChange={(value) => void review(value)}
              disabled={busy}
            >
              <SelectTrigger
                aria-label="Collection to share"
                className="w-full min-w-0 text-xs *:data-[slot=select-value]:truncate"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent
                position="popper"
                className="w-(--radix-select-trigger-width)"
              >
                <SelectItem value="empty">
                  Start with an empty collection
                </SelectItem>
                {collections
                  .filter((collection) => !collection.repository)
                  .map((collection) => (
                    <SelectItem
                      key={collection.id}
                      value={collection.id}
                      className="wrap-anywhere"
                    >
                      {collection.name}
                    </SelectItem>
                  ))}
              </SelectContent>
            </Select>
            {source !== "empty" && (
              <>
                <div className="flex flex-wrap gap-4 text-xs">
                  {[true, false].map((existing) => (
                    <label
                      key={String(existing)}
                      className="flex cursor-pointer items-center gap-2"
                    >
                      <input
                        type="radio"
                        name="linkMode"
                        className="accent-[var(--app-accent)]"
                        disabled={busy}
                        checked={link === existing}
                        onChange={() => setLink(existing)}
                      />
                      {existing ? "Link this collection" : "Link a copy"}
                    </label>
                  ))}
                </div>
                <p className="text-xs text-[var(--app-dim)]">
                  {link
                    ? "Future edits to this collection will update repository files."
                    : "Your original collection stays unchanged."}{" "}
                  Inline credentials become variables in ignored{" "}
                  <code>*.local.json</code> files.
                </p>
              </>
            )}
            {operation === "preview" && (
              <p role="status" className="text-xs text-[var(--app-dim)]">
                Reviewing variables…
              </p>
            )}
            {preview && (
              <>
                <div className="divide-y divide-[var(--app-line)] rounded-md border border-[var(--app-line)] text-xs">
                  {preview.map((scope) => (
                    <ScopeReview
                      key={scope.environmentId ?? "collection"}
                      scope={scope}
                      disabled={busy}
                    />
                  ))}
                </div>
                <p className="text-xs text-[var(--app-dim)]">
                  Requests and shared values go into Git. Check URLs, bodies,
                  scripts and custom headers for secrets before committing.
                </p>
              </>
            )}
            {error && (
              <div role="alert" className="space-y-2 text-xs">
                <p className="text-destructive">{error}</p>
                {source !== "empty" && (
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    disabled={busy}
                    onClick={() => void review(source)}
                  >
                    Refresh preview
                  </Button>
                )}
              </div>
            )}
          </div>
          <DialogFooter className="m-0 shrink-0 flex-row flex-wrap justify-end border-[var(--app-line)] bg-transparent p-3">
            <Button
              type="button"
              variant="ghost"
              size="sm"
              disabled={busy}
              onClick={onClose}
            >
              Cancel
            </Button>
            <Button
              type="submit"
              size="sm"
              disabled={busy || (source !== "empty" && !preview)}
            >
              {operation === "create"
                ? "Creating…"
                : source === "empty"
                  ? "Create collection"
                  : link
                    ? "Link collection"
                    : "Create copy"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function ScopeReview({
  scope,
  disabled,
}: {
  scope: RepositoryPublishScope;
  disabled: boolean;
}) {
  const name = scope.environmentId ?? "collection";
  return (
    <section className="space-y-1 p-3">
      <h3 className="mb-2 font-medium">
        {scope.environmentId === null ? "Collection" : scope.name}
      </h3>
      {!scope.sharedKeys.length && !scope.secretKeys.length && (
        <p className="text-[var(--app-dim)]">No variables</p>
      )}
      {[...scope.sharedKeys, ...scope.localByDefault].map((key) => (
        <label
          key={key}
          className="flex min-h-6 cursor-pointer items-center gap-2"
        >
          <code className="min-w-0 flex-1">{key}</code>
          <input
            type="checkbox"
            className="peer accent-[var(--app-accent)]"
            defaultChecked={scope.localByDefault.includes(key)}
            name={name}
            value={key}
            disabled={disabled}
          />
          <span className="text-[var(--app-dim)] peer-checked:text-[var(--app-text)]">
            Keep local
          </span>
        </label>
      ))}
      {scope.secretKeys
        .filter((key) => !scope.localByDefault.includes(key))
        .map((key) => (
          <div key={key} className="flex min-h-6 items-center gap-2">
            <code className="min-w-0 flex-1">{key}</code>
            <LockKeyhole className="size-3 text-[var(--app-dim)]" />
            <span className="text-[var(--app-dim)]">Required secret</span>
          </div>
        ))}
    </section>
  );
}
