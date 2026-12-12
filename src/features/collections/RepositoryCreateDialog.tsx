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
  onClose: (createdId?: string) => void;
}) {
  const collections = useWorkspaceStore((state) => state.collections);
  const openRepository = useWorkspaceStore((state) => state.openRepository);
  const [source, setSource] = useState(initial?.id ?? "empty");
  const [link, setLink] = useState(Boolean(initial));
  const [operation, setOperation] = useState<"preview" | "create">();
  const [preview, setPreview] = useState(initial?.preview);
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

  const reviewScopes = preview?.filter(
    (scope) =>
      scope.environmentId !== null ||
      scope.enabledKeys.length ||
      scope.disabledKeys.length ||
      scope.secretKeys.length,
  );
  const needsConfirmation = preview?.some(
    (scope) =>
      !scope.confirmedCredentials && publicCredentials(scope).length > 0,
  );

  const createDisabled =
    busy || needsConfirmation || (source !== "empty" && !preview);

  async function create() {
    if (createDisabled) return;
    setOperation("create");
    setError(undefined);
    try {
      const id = await openRepository(
        root,
        preview
          ? { kind: link ? "link" : "copy", source, preview }
          : { kind: "create" },
      );
      if (id) onClose(id);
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
        className="block overflow-hidden border border-[var(--app-line)] bg-[var(--app-panel)] p-0 text-[var(--app-text)] sm:max-w-xl"
      >
        <form
          className="flex max-h-[calc(100dvh-2rem)] flex-col"
          onSubmit={(event) => {
            event.preventDefault();
            void create();
          }}
        >
          <div className="app-scroll min-h-0 space-y-4 overflow-y-auto p-4 wrap-anywhere">
            <div className="space-y-1">
              <DialogTitle className="text-sm">
                Set up repository collection
              </DialogTitle>
              <DialogDescription className="text-xs leading-5 text-muted-foreground">
                <code>{root}/.conductor</code>
              </DialogDescription>
            </div>
            <Select
              value={source}
              onValueChange={(value) => void review(value)}
              disabled={busy}
            >
              <SelectTrigger
                aria-label="Source collection"
                className="w-full min-w-0 bg-secondary *:data-[slot=select-value]:truncate"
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
                <div className="flex flex-wrap gap-x-4 gap-y-2 text-sm">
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
                <p className="text-xs leading-5 text-muted-foreground">
                  {link
                    ? "Future edits to this collection will update repository files."
                    : "Your original collection stays unchanged."}{" "}
                  Credentials in auth fields and recognized headers become
                  private variables in ignored <code>*.local.json</code> files.
                </p>
              </>
            )}
            {operation === "preview" && (
              <p
                role="status"
                className="text-xs leading-5 text-muted-foreground"
              >
                Reviewing variables…
              </p>
            )}
            {preview && reviewScopes?.length ? (
              <>
                <div className="space-y-1 text-xs">
                  <h3 className="text-sm font-medium">Review visibility</h3>
                  <p className="text-[var(--app-dim)]">
                    Public values are readable by anyone with repository access.
                    Private values stay in ignored files. Mark a private value
                    required to publish its name with a blank placeholder.
                  </p>
                </div>
                <div className="divide-y divide-[var(--app-line)] rounded-md border border-[var(--app-line)] text-xs">
                  {reviewScopes.map((scope) => (
                    <ScopeReview
                      key={scope.path}
                      scope={scope}
                      disabled={busy}
                      onChange={(next) =>
                        setPreview(
                          preview.map((item) => (item === scope ? next : item)),
                        )
                      }
                    />
                  ))}
                </div>
                <FileSummary scopes={preview} />
              </>
            ) : null}
            {preview && (
              <p className="text-xs leading-5 text-muted-foreground">
                Requests are public. Check URLs, bodies, scripts and custom
                headers for secrets. You choose when to commit and push in Git.
              </p>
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
              onClick={() => onClose()}
            >
              Cancel
            </Button>
            <Button type="submit" size="sm" disabled={createDisabled}>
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

function publicCredentials(scope: RepositoryPublishScope) {
  return scope.sharedKeys.filter((key) => scope.credentialKeys.includes(key));
}

function Visibility({
  label,
  isPublic,
  disabled,
  onChange,
}: {
  label: string;
  isPublic: boolean;
  disabled: boolean;
  onChange: (isPublic: boolean) => void;
}) {
  return (
    <select
      aria-label={label}
      disabled={disabled}
      className="h-7 shrink-0 rounded-md border bg-secondary px-2 text-xs focus-visible:outline-1 focus-visible:outline-ring"
      value={isPublic ? "public" : "private"}
      onChange={(event) => onChange(event.target.value === "public")}
    >
      <option value="private">Private</option>
      <option value="public">Public</option>
    </select>
  );
}

function ScopeReview({
  scope,
  disabled,
  onChange,
}: {
  scope: RepositoryPublishScope;
  disabled: boolean;
  onChange: (scope: RepositoryPublishScope) => void;
}) {
  const name = scope.environmentId === null ? "Collection" : scope.name;
  const credentials = publicCredentials(scope);
  const inline = scope.secretKeys.filter(
    (key) => !scope.enabledKeys.includes(key),
  );

  function changeKey(key: string, isPublic: boolean, required: boolean) {
    const sharedKeys = scope.sharedKeys.filter((item) => item !== key);
    const secretKeys = scope.secretKeys.filter((item) => item !== key);
    if (isPublic) sharedKeys.push(key);
    if (required) secretKeys.push(key);
    onChange({ ...scope, sharedKeys, secretKeys, confirmedCredentials: false });
  }

  return (
    <section className="space-y-2 p-3">
      <div className="flex items-center justify-between gap-2">
        <h4 className="font-medium">{name}</h4>
        {scope.environmentId && (
          <Visibility
            label={`Visibility of environment ${name}`}
            disabled={disabled}
            isPublic={!scope.privateEnvironment}
            onChange={(isPublic) =>
              onChange({
                ...scope,
                privateEnvironment: !isPublic,
                sharedKeys: [],
                secretKeys: [],
                confirmedCredentials: false,
              })
            }
          />
        )}
      </div>
      {scope.privateEnvironment ? (
        <p className="text-[var(--app-dim)]">
          The environment name and all values stay private.
        </p>
      ) : (
        <>
          {!scope.enabledKeys.length &&
            !scope.disabledKeys.length &&
            !inline.length && (
              <p className="text-[var(--app-dim)]">No variables</p>
            )}
          {scope.enabledKeys.map((key) => {
            const isPublic = scope.sharedKeys.includes(key);
            return (
              <div key={key} className="flex flex-wrap items-center gap-2">
                <code className="min-w-0 flex-1">{key}</code>
                {!isPublic && (
                  <label className="flex cursor-pointer items-center gap-1">
                    <input
                      type="checkbox"
                      className="accent-[var(--app-accent)]"
                      aria-label={`Require ${key} in ${name}`}
                      checked={scope.secretKeys.includes(key)}
                      disabled={disabled}
                      onChange={(event) =>
                        changeKey(key, false, event.target.checked)
                      }
                    />
                    Required
                  </label>
                )}
                <Visibility
                  label={`Visibility of ${key} in ${name}`}
                  isPublic={isPublic}
                  disabled={disabled}
                  onChange={(value) => changeKey(key, value, false)}
                />
              </div>
            );
          })}
          {inline.map((key) => (
            <p key={key}>
              <code>{key}</code> · Private · Required
            </p>
          ))}
          {scope.disabledKeys.map((key) => (
            <p className="text-[var(--app-dim)]" key={key}>
              <code>{key}</code> · Private · Disabled
            </p>
          ))}
          {credentials.length > 0 && (
            <label className="flex cursor-pointer items-start gap-2 rounded-md border border-amber-500/40 bg-amber-500/5 p-2 leading-5">
              <input
                type="checkbox"
                className="mt-0.5 accent-[var(--app-accent)]"
                checked={scope.confirmedCredentials}
                disabled={disabled}
                onChange={(event) =>
                  onChange({
                    ...scope,
                    confirmedCredentials: event.target.checked,
                  })
                }
              />
              <span>
                I confirm that the credential values for{" "}
                <strong>{credentials.join(", ")}</strong> can be public in{" "}
                <code>{scope.path}</code>, even if masked.
              </span>
            </label>
          )}
        </>
      )}
    </section>
  );
}

function FileSummary({ scopes }: { scopes: RepositoryPublishScope[] }) {
  const paths: string[] = [];
  let publicCount = 0;
  let privateCount = 0;
  let requiredCount = 0;
  for (const scope of scopes) {
    const publicKeys = new Set(scope.sharedKeys);
    const privateKeys = new Set(
      [...scope.enabledKeys, ...scope.disabledKeys, ...scope.secretKeys].filter(
        (key) => !publicKeys.has(key),
      ),
    );
    publicCount += publicKeys.size;
    privateCount += privateKeys.size;
    requiredCount += scope.secretKeys.length;
    if (!scope.privateEnvironment) paths.push(scope.path);
    if (scope.privateEnvironment || privateKeys.size)
      paths.push(scope.path.replace(/\.json$/, ".local.json"));
  }
  return (
    <details className="text-xs">
      <summary className="cursor-pointer">
        {paths.length} variable {paths.length === 1 ? "file" : "files"} ·{" "}
        {publicCount} public values · {privateCount} private values ·{" "}
        {requiredCount} required
      </summary>
      <ul className="mt-1 text-[var(--app-dim)]">
        {paths.map((path) => (
          <li key={path}>
            <code>{path}</code>
          </li>
        ))}
      </ul>
    </details>
  );
}
