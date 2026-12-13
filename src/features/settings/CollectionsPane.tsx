import { RepositoryIcon } from "@/features/collections/RepositoryIcon";
import { openSettings } from "@/features/shell/openSettings";
import { open } from "@tauri-apps/plugin-dialog";
import type { RepositoryPublishScope } from "@/bindings";
import RepositoryCreateDialog from "@/features/collections/RepositoryCreateDialog";
import { mayDiscardDrafts } from "@/features/workspace/discardDrafts";
import { type ReactNode, useEffect, useRef, useState } from "react";
import {
  ChevronDown,
  ChevronRight,
  Download,
  Library,
  Plus,
  Trash2,
  Upload,
} from "lucide-react";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuShortcut,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { cn } from "@/lib/utils";
import type {
  CollectionProfile,
  CollectionStats,
  CollectionSummary,
  MethodCount,
  VariableTarget,
} from "@/features/types";
import {
  remapEnvironment,
  showCollection,
  waitForRepositoryRefresh,
  useWorkspaceStore,
} from "@/features/workspace/workspaceStore";
import { api } from "@/lib/tauri";
import {
  drawerAction,
  EditableTitle,
  ListDrawer,
  SectionTitle,
} from "./SettingsParts";

export function CollectionsPane() {
  const collections = useWorkspaceStore((state) => state.collections);
  const activeCollectionId = useWorkspaceStore(
    (state) => state.activeCollectionId,
  );
  const deleteCollection = useWorkspaceStore((state) => state.deleteCollection);
  const renameCollection = useWorkspaceStore((state) => state.renameCollection);
  const createCollection = useWorkspaceStore((state) => state.createCollection);
  const pickAndImportCollection = useWorkspaceStore(
    (state) => state.pickAndImportCollection,
  );
  const setError = useWorkspaceStore((state) => state.setError);
  const [stats, setStats] = useState<Map<string, CollectionStats>>(
    () => new Map(),
  );
  // The page opens on the collection shown in the sidebar; a deleted
  // selection falls back to it as well.
  const [selectedId, setSelectedId] = useState(activeCollectionId);
  const selected =
    collections.find((collection) => collection.id === selectedId) ??
    collections.find((collection) => collection.id === activeCollectionId) ??
    collections[0];
  const [renaming, setRenaming] = useState(false);
  const [confirmingDelete, setConfirmingDelete] = useState(false);
  // The last import or export, shown here because the error banner is hidden
  // behind the Settings dialog.
  const [fileStatus, setFileStatus] = useState<{
    failed: boolean;
    text: string;
  } | null>(null);

  // Counts are read only while this page is open, and again whenever the
  // collection list changes.
  useEffect(() => {
    let current = true;
    api
      .listCollectionStats()
      .then((rows) => {
        if (current) setStats(new Map(rows.map((row) => [row.id, row])));
      })
      .catch(setError);
    return () => {
      current = false;
    };
  }, [collections, setError]);

  function select(collectionId: string) {
    setSelectedId(collectionId);
    setRenaming(false);
    setConfirmingDelete(false);
  }

  function startRename() {
    setRenaming(true);
    setConfirmingDelete(false);
  }

  function finishRename(collection: CollectionSummary, name: string | null) {
    setRenaming(false);
    const trimmed = name?.trim();
    if (!trimmed || trimmed === collection.name) return;
    void renameCollection(collection.id, trimmed);
  }

  // Like a new environment: made with a placeholder name and renamed at once.
  async function createAndRename() {
    const created = await createCollection("New collection");
    if (!created) return;
    select(created);
    startRename();
  }

  async function importAndSelect() {
    setFileStatus(null);
    try {
      const imported = await pickAndImportCollection();
      if (!imported) return;
      select(imported.id);
      setFileStatus({ failed: false, text: `Imported “${imported.name}”` });
    } catch (error) {
      setFileStatus({ failed: true, text: `Import failed: ${String(error)}` });
    }
  }

  async function exportCollection(
    collection: CollectionSummary,
    includeEnvironments: boolean,
  ) {
    setFileStatus(null);
    try {
      const result = await api.exportPostmanCollection(
        collection.id,
        includeEnvironments,
      );
      if (!result) return;
      const [fileName, exported] = result;
      setFileStatus({
        failed: false,
        text: includeEnvironments
          ? `Exported ${fileName} and ${plural(exported, "environment file")}`
          : `Exported ${fileName}`,
      });
    } catch (error) {
      setFileStatus({ failed: true, text: `Export failed: ${String(error)}` });
    }
  }

  function askDelete() {
    setConfirmingDelete(true);
    setRenaming(false);
  }

  // While this pane is open, ⌘N makes a collection instead of a request, ⌘⇧N
  // and ⌘D do nothing rather than act on the hidden workspace (see
  // hotkeys.ts), and ⌘I, ⌘E and ⌘⌫ are handled here. Read through a ref so
  // the listeners see the current selection.
  const shortcuts = {
    new: () => void createAndRename(),
    import: () => void importAndSelect(),
    export: () => {
      if (selected) void exportCollection(selected, false);
    },
    remove: () => {
      if (selected) askDelete();
    },
  };
  const shortcutsRef = useRef(shortcuts);
  useEffect(() => {
    shortcutsRef.current = shortcuts;
  });
  useEffect(() => {
    function onNew(event: Event) {
      event.preventDefault();
      shortcutsRef.current.new();
    }
    function claim(event: Event) {
      event.preventDefault();
    }
    function onKeyDown(event: KeyboardEvent) {
      if (
        document.querySelector(
          '[role="dialog"][data-state="open"]:not([data-settings])',
        )
      )
        return;
      if (!(event.metaKey || event.ctrlKey) || event.shiftKey) return;
      // In a text field (the rename) these keep their editing meaning, such
      // as Ctrl+E for line end and ⌘⌫ for delete to line start.
      const target = event.target;
      if (
        target instanceof HTMLElement &&
        (target.isContentEditable || target.matches("input, textarea"))
      ) {
        return;
      }
      const key = event.key.toLowerCase();
      if (key === "i") {
        event.preventDefault();
        shortcutsRef.current.import();
      }
      if (key === "e") {
        event.preventDefault();
        shortcutsRef.current.export();
      }
      if (key === "backspace" || key === "delete") {
        event.preventDefault();
        shortcutsRef.current.remove();
      }
    }
    window.addEventListener("conductor:new", onNew);
    window.addEventListener("conductor:new-folder", claim);
    window.addEventListener("conductor:duplicate", claim);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("conductor:new", onNew);
      window.removeEventListener("conductor:new-folder", claim);
      window.removeEventListener("conductor:duplicate", claim);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, []);

  return (
    <div>
      <SectionTitle title="Collections" />
      {fileStatus ? (
        <div
          className={cn(
            "-mt-1 mb-3 truncate text-xs",
            fileStatus.failed ? "text-destructive" : "text-[var(--app-dim)]",
          )}
          role="status"
          title={fileStatus.text}
        >
          {fileStatus.text}
        </div>
      ) : null}
      {selected ? (
        <div
          className={cn(
            "grid gap-4",
            collections.length > 1 &&
              "grid-cols-1 min-[52rem]:grid-cols-[184px_minmax(0,1fr)]",
          )}
        >
          {collections.length > 1 ? (
            <ListDrawer
              title={`All (${collections.length})`}
              items={collections.map((collection) => ({
                id: collection.id,
                name: collection.name,
                icon: collection.repository && <RepositoryIcon />,
                markTitle:
                  collection.id === activeCollectionId
                    ? "Open in the sidebar"
                    : undefined,
                aside: stats.get(collection.id)?.requestCount ?? "",
              }))}
              selectedId={selected.id}
              onSelect={select}
              createTitle="New collection (⌘N)"
              onCreate={() => void createAndRename()}
              actions={
                <Button
                  variant="ghost"
                  size="icon"
                  className={drawerAction}
                  title="Import Postman collection (⌘I)"
                  aria-label="Import collection"
                  onClick={() => void importAndSelect()}
                >
                  <Upload className="size-4" />
                </Button>
              }
            />
          ) : null}
          <CollectionDetail
            key={selected.id}
            onLinked={select}
            collection={selected}
            stats={stats.get(selected.id)}
            renaming={renaming}
            confirmingDelete={confirmingDelete}
            onStartRename={startRename}
            onFinishRename={(name) => finishRename(selected, name)}
            onAskDelete={askDelete}
            onCancelDelete={() => setConfirmingDelete(false)}
            onDelete={() => {
              setConfirmingDelete(false);
              void deleteCollection(selected.id);
            }}
            onExport={(includeEnvironments) =>
              void exportCollection(selected, includeEnvironments)
            }
            // With one collection there is no list, so its buttons move here.
            onCreate={
              collections.length > 1 ? undefined : () => void createAndRename()
            }
            onImport={
              collections.length > 1 ? undefined : () => void importAndSelect()
            }
          />
        </div>
      ) : (
        <div className="flex flex-col items-center border-t px-4 py-12 text-center">
          <Library className="size-5 text-[var(--app-dim)]" />
          <div className="mt-3 text-sm font-medium">No collections</div>
          <div className="mt-4 flex flex-wrap justify-center gap-2">
            <Button
              title="New collection (⌘N)"
              onClick={() => void createAndRename()}
            >
              <Plus className="size-4" />
              New collection
            </Button>
            <Button
              variant="outline"
              title="Import Postman collection (⌘I)"
              onClick={() => void importAndSelect()}
            >
              <Upload className="size-4" />
              Import
            </Button>
          </div>
        </div>
      )}
    </div>
  );
}

function CollectionDetail({
  onLinked,
  collection,
  stats,
  renaming,
  confirmingDelete,
  onStartRename,
  onFinishRename,
  onAskDelete,
  onCancelDelete,
  onDelete,
  onExport,
  onCreate,
  onImport,
}: {
  onLinked: (id: string) => void;
  collection: CollectionSummary;
  stats: CollectionStats | undefined;
  renaming: boolean;
  confirmingDelete: boolean;
  onStartRename: () => void;
  // `null` cancels the rename.
  onFinishRename: (name: string | null) => void;
  onAskDelete: () => void;
  onCancelDelete: () => void;
  onDelete: () => void;
  onExport: (includeEnvironments: boolean) => void;
  onCreate?: () => void;
  onImport?: () => void;
}) {
  // Only the selected collection's profile is ever read; this component
  // remounts per selection, so the state belongs to one collection.
  const [profile, setProfile] = useState<CollectionProfile | null>(null);
  const setError = useWorkspaceStore((state) => state.setError);
  useEffect(() => {
    let current = true;
    api
      .getCollectionProfile(collection.id)
      .then((result) => {
        if (current) setProfile(result);
      })
      .catch(setError);
    return () => {
      current = false;
    };
  }, [collection.id, collection.repository, setError]);

  const requestCount =
    profile?.methods.reduce((sum, entry) => sum + entry.count, 0) ?? 0;
  const environmentCount = profile?.environments.filter(
    (env) => !env.private,
  ).length;
  const refreshing = useWorkspaceStore((state) => state.refreshingRepositories);
  const repository = collection.repository;
  const [setup, setSetup] = useState<{
    root: string;
    preview: RepositoryPublishScope[];
  }>();
  const [working, setWorking] = useState(false);
  const [incoming, setIncoming] = useState<{
    root: string;
    manifest: string;
    name: string;
  }>();
  const [unlinkRoot, setUnlinkRoot] = useState<string>();
  const [linkMessage, setLinkMessage] = useState<string>();
  async function adopt() {
    if (!incoming) return;
    setWorking(true);
    setLinkMessage(undefined);
    try {
      const id = await useWorkspaceStore
        .getState()
        .openRepository(incoming.root, {
          kind: "adopt",
          source: collection.id,
          manifest: incoming.manifest,
        });
      if (id) {
        setIncoming(undefined);
        onLinked(id);
      }
    } catch (error) {
      setLinkMessage(String(error));
    } finally {
      setWorking(false);
    }
  }
  async function changeLink(deleteFromRoot: string | null = null) {
    setLinkMessage(undefined);
    setWorking(true);
    try {
      if (!repository) {
        const root = await open({
          directory: true,
          multiple: false,
          title: "Link collection to folder",
        });
        if (!root) return;
        const existing = await api.inspectRepository(root);
        if (existing) {
          const [manifest, name] = existing;
          setIncoming({ root, manifest, name });
          return;
        }
        setSetup({
          root,
          preview: await api.previewRepositoryPublish(collection.id),
        });
        return;
      }
      const get = useWorkspaceStore.getState;
      const active = get().activeCollectionId === collection.id;
      const approved = active ? await mayDiscardDrafts(get) : () => true;
      if (!approved) return;
      await waitForRepositoryRefresh();
      const [result, warning] = await api.unlinkRepository(
        collection.id,
        deleteFromRoot,
      );
      remapEnvironment(result, collection.id);
      setUnlinkRoot(undefined);
      if (warning) setLinkMessage(warning);
      if (active) await showCollection(result, approved);
      else useWorkspaceStore.setState({ collections: result.collections });
      await get().loadEnvironments();
    } catch (error) {
      setLinkMessage(String(error));
    } finally {
      setWorking(false);
    }
  }

  const collectionTarget = {
    scope: "collection",
    collectionId: collection.id,
  } as const;

  return (
    <div className="@container min-w-0">
      <div className="mb-3 -ml-2 flex min-h-8 flex-wrap items-center gap-2">
        <EditableTitle
          name={collection.name}
          label="Collection name"
          editing={renaming}
          onStartEdit={onStartRename}
          onFinishEdit={onFinishRename}
        />
        {renaming || !onImport ? null : (
          <Button
            variant="ghost"
            size="icon"
            className="size-7 shrink-0 border border-input text-foreground/85 hover:text-[var(--app-text)]"
            title="Import Postman collection (⌘I)"
            aria-label="Import collection"
            onClick={onImport}
          >
            <Upload className="size-4" />
          </Button>
        )}
        {renaming || !onCreate ? null : (
          <Button
            variant="ghost"
            size="icon"
            className="size-7 shrink-0 border border-input text-foreground/85 hover:text-[var(--app-text)]"
            title="New collection (⌘N)"
            aria-label="New collection"
            onClick={onCreate}
          >
            <Plus className="size-4" />
          </Button>
        )}
        {renaming ? null : (
          <div className="flex shrink-0">
            <Button
              variant="ghost"
              className="h-7 gap-1.5 rounded-r-none border border-input px-2 text-xs text-foreground/85 hover:text-[var(--app-text)]"
              title="Export as a Postman collection (⌘E)"
              onClick={() => onExport(false)}
            >
              <Download className="size-4" />
              Export
            </Button>
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <Button
                  variant="ghost"
                  size="icon"
                  className="h-7 w-6 rounded-l-none border border-l-0 border-[var(--app-line)] text-[var(--app-dim)] hover:text-[var(--app-text)]"
                  title="Export options"
                  aria-label="Export options"
                >
                  <ChevronDown className="size-4" />
                </Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end" className="w-64">
                <DropdownMenuItem onSelect={() => onExport(false)}>
                  <Download />
                  <ExportOption
                    title="Collection"
                    detail={
                      repository
                        ? "Public values only"
                        : "Includes stored variables"
                    }
                  />
                  <DropdownMenuShortcut>⌘E</DropdownMenuShortcut>
                </DropdownMenuItem>
                <DropdownMenuItem
                  disabled={!environmentCount}
                  onSelect={() => onExport(true)}
                >
                  <Download />
                  <ExportOption
                    title="Collection + environments"
                    detail={
                      environmentCount === undefined
                        ? "Loading…"
                        : environmentCount
                          ? `${plural(environmentCount, "environment")} · ${repository ? "Public values only" : "Includes private values"}`
                          : repository
                            ? "No public environments"
                            : "No environments"
                    }
                  />
                </DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          </div>
        )}
        {renaming ? null : (
          <Button
            variant="ghost"
            className="h-7 shrink-0 gap-1.5 border border-input px-2 text-xs text-foreground/85 hover:bg-destructive/10 hover:text-destructive"
            title={
              repository
                ? "Remove from this device (⌘⌫)"
                : "Delete collection (⌘⌫)"
            }
            onClick={onAskDelete}
            aria-expanded={confirmingDelete}
          >
            <Trash2 className="size-4" />
            {repository ? "Remove…" : "Delete"}
          </Button>
        )}
      </div>

      <section aria-label="Storage" className="border-t py-4 text-xs">
        {repository && (
          <>
            <h3 className="text-sm font-medium">Linked folder</h3>
            <p className="mt-1 select-text wrap-anywhere text-[var(--app-dim)]">
              {repository.root}
            </p>
          </>
        )}
        {repository?.issue && (
          <p
            role="status"
            className="mt-2 max-h-24 overflow-auto text-amber-300 whitespace-pre-line wrap-anywhere"
          >
            {repository.issue}
          </p>
        )}
        <div className="mt-2 flex flex-wrap gap-2">
          {repository && (
            <>
              <Button
                size="sm"
                variant="outline"
                disabled={working || refreshing}
                onClick={() =>
                  void useWorkspaceStore.getState().refreshRepositories()
                }
              >
                {refreshing ? "Refreshing…" : "Refresh"}
              </Button>
              <Button
                size="sm"
                variant="outline"
                disabled={working || refreshing}
                onClick={async () => {
                  setWorking(true);
                  setLinkMessage(undefined);
                  try {
                    const root = await open({
                      directory: true,
                      multiple: false,
                      title: "Locate linked folder",
                    });
                    if (root)
                      await useWorkspaceStore
                        .getState()
                        .relinkRepository(collection.id, root);
                  } catch (error) {
                    setLinkMessage(String(error));
                  } finally {
                    setWorking(false);
                  }
                }}
              >
                Locate folder…
              </Button>
            </>
          )}
          <Button
            variant="outline"
            size="sm"
            disabled={working || refreshing}
            onClick={() => {
              if (repository) {
                setLinkMessage(undefined);
                setUnlinkRoot(repository.root);
              } else void changeLink();
            }}
          >
            {repository ? "Unlink…" : "Link to folder…"}
          </Button>
        </div>
      </section>
      {unlinkRoot ? (
        <UnlinkDialog
          name={collection.name}
          root={unlinkRoot}
          working={working}
          error={linkMessage}
          onClose={() => {
            setUnlinkRoot(undefined);
            setLinkMessage(undefined);
          }}
          onUnlink={(remove) => void changeLink(remove ? unlinkRoot : null)}
        />
      ) : linkMessage && !incoming ? (
        <p role="alert" className="mb-3 text-xs text-destructive wrap-anywhere">
          {linkMessage}
        </p>
      ) : null}
      {incoming && (
        <Dialog
          open
          onOpenChange={(open) => {
            if (!open && !working) {
              setIncoming(undefined);
              setLinkMessage(undefined);
            }
          }}
        >
          <DialogContent>
            <DialogHeader>
              <DialogTitle>
                Use “{incoming.name}” from the linked folder?
              </DialogTitle>
              <DialogDescription>
                This replaces “{collection.name}” on this device. Any requests,
                environments or variables that differ will be lost.
              </DialogDescription>
            </DialogHeader>
            {linkMessage && (
              <p
                role="alert"
                className="text-xs text-destructive wrap-anywhere"
              >
                {linkMessage}
              </p>
            )}
            <DialogFooter>
              <Button
                variant="ghost"
                disabled={working}
                onClick={() => {
                  setIncoming(undefined);
                  setLinkMessage(undefined);
                }}
              >
                Cancel
              </Button>
              <Button
                variant="destructive"
                disabled={working}
                onClick={() => void adopt()}
              >
                Use folder version
              </Button>
            </DialogFooter>
          </DialogContent>
        </Dialog>
      )}
      {setup && (
        <RepositoryCreateDialog
          root={setup.root}
          initial={{ id: collection.id, preview: setup.preview }}
          onClose={(id) => {
            setSetup(undefined);
            if (id) onLinked(id);
          }}
        />
      )}

      {confirmingDelete ? (
        <div
          className="mb-3 border border-destructive/40 bg-destructive/10 px-3 py-2.5 text-xs"
          style={{ borderRadius: "var(--app-radius-lg)" }}
          role="alertdialog"
          aria-label={
            repository ? "Remove from this device" : `Delete ${collection.name}`
          }
        >
          <div className="text-sm">
            {repository ? "Remove" : "Delete"}{" "}
            <span className="font-semibold text-destructive">
              {collection.name}
            </span>
            {repository ? " from this device?" : "?"}
          </div>
          <div className="mt-0.5 text-[var(--app-dim)]">
            {repository ? (
              "Files stay in place. Unsaved drafts will be lost."
            ) : (
              <>
                {stats
                  ? `${plural(stats.requestCount, "request")}, ${plural(stats.folderCount, "folder")}, ${plural(stats.environmentCount, "environment")} and their variables go with it. `
                  : "Its requests, folders, environments and variables go with it. "}
                This cannot be undone.
              </>
            )}
          </div>
          <div className="mt-2.5 flex justify-end gap-2">
            <Button
              variant="ghost"
              className="h-7 border border-input px-2.5 text-xs text-foreground/85"
              onClick={onCancelDelete}
            >
              Cancel
            </Button>
            <Button
              variant="destructive"
              className="h-7 px-2.5 text-xs"
              autoFocus
              onClick={onDelete}
            >
              {repository ? "Remove" : "Delete collection"}
            </Button>
          </div>
        </div>
      ) : null}

      <div className="grid grid-cols-2 gap-y-3 border-y py-3 @[30rem]:grid-cols-4">
        <Count value={stats?.requestCount} label="Requests" />
        <Count value={stats?.folderCount} label="Folders" />
        <Count value={stats?.environmentCount} label="Environments" />
        <button
          aria-label={`Edit collection variables for ${collection.name}`}
          className="relative rounded-md pr-5 text-left hover:bg-muted hover:text-primary"
          onClick={() =>
            openSettings({ tab: "variables", target: collectionTarget })
          }
        >
          <Count value={profile?.collectionVariableCount} label="Variables" />
          <ChevronRight className="absolute top-1/2 right-2 size-4 -translate-y-1/2" />
        </button>
      </div>

      {profile ? (
        <>
          {profile.methods.length ? (
            <Section title="Methods" aside={plural(requestCount, "request")}>
              <MethodMix methods={profile.methods} total={requestCount} />
            </Section>
          ) : null}
          {profile.environments.length || profile.collectionVariableCount ? (
            <Section title="Environments" aside="Variables">
              {profile.environments.map((environment) => (
                <VariableLink
                  key={environment.id}
                  name={environment.name}
                  count={environment.variableCount}
                  target={{
                    scope: "environment",
                    environmentId: environment.id,
                  }}
                />
              ))}
              <VariableLink
                name="Collection-level"
                count={profile.collectionVariableCount}
                target={collectionTarget}
              />
            </Section>
          ) : null}
          <Section title="Details">
            <dl className="text-xs">
              <Fact label="Created" value={formatDate(profile.createdAt)} />
              <Fact
                label="Last edited"
                value={
                  profile.lastEditedAt ? formatDate(profile.lastEditedAt) : null
                }
              />
              <Fact
                label="Deepest nesting"
                value={
                  profile.deepestNesting
                    ? plural(profile.deepestNesting, "folder")
                    : "flat"
                }
              />
              <Fact
                label="Largest folder"
                value={
                  profile.largestFolder
                    ? `${profile.largestFolder.name} · ${profile.largestFolder.requestCount}`
                    : null
                }
              />
              <Fact label="Latest request" value={profile.latestRequest} />
              <Fact
                label="URLs using variables"
                value={String(profile.variableUrlCount)}
              />
            </dl>
          </Section>
        </>
      ) : (
        <div className="py-6 text-xs text-muted-foreground" role="status">
          Loading collection details…
        </div>
      )}
    </div>
  );
}

function ExportOption({ title, detail }: { title: string; detail: string }) {
  return (
    <span className="min-w-0">
      <span className="block text-xs">{title}</span>
      <span className="block whitespace-normal text-xs text-[var(--app-dim)]">
        {detail}
      </span>
    </span>
  );
}

function Count({
  value,
  label: text,
}: {
  value: number | undefined;
  label: string;
}) {
  return (
    <div>
      {/* Holds the height while the counts load. */}
      <div className="text-base font-semibold tabular-nums">{value ?? "–"}</div>
      <div className="truncate text-xs text-muted-foreground">{text}</div>
    </div>
  );
}

function Section({
  title,
  aside,
  children,
}: {
  title: string;
  aside?: string;
  children: ReactNode;
}) {
  return (
    <div className="border-b py-4 last:border-b-0">
      <div className="mb-2 flex items-center justify-between gap-2">
        <h3 className="text-sm font-medium">{title}</h3>
        {aside ? (
          <span className="text-xs text-muted-foreground">{aside}</span>
        ) : null}
      </div>
      {children}
    </div>
  );
}

function VariableLink({
  name,
  count,
  target,
}: {
  name: string;
  count: number;
  target: VariableTarget;
}) {
  return (
    <button
      className="flex h-8 w-full items-center gap-2 rounded-md text-left text-sm hover:bg-muted hover:text-primary"
      title={`Edit ${name} variables`}
      onClick={() => openSettings({ tab: "variables", target })}
    >
      <span className="min-w-0 flex-1 truncate">{name}</span>
      <span className="app-mono text-xs text-[var(--app-dim)]">{count}</span>
      <ChevronRight className="size-4 text-[var(--app-dim)]" />
    </button>
  );
}

function Fact({ label: text, value }: { label: string; value: string | null }) {
  return (
    <div className="flex h-7 items-center justify-between gap-3">
      <dt className="shrink-0 text-[var(--app-dim)]">{text}</dt>
      <dd
        title={value ?? undefined}
        className="app-mono min-w-0 truncate text-foreground"
      >
        {value ?? "–"}
      </dd>
    </div>
  );
}

// A stacked bar in the sidebar's method colours; `data-method` picks the
// colour through the rules in index.css.
function MethodMix({
  methods,
  total,
}: {
  methods: MethodCount[];
  total: number;
}) {
  return (
    <>
      <div className="mb-2 flex h-2 gap-px overflow-hidden rounded-[2px]">
        {methods.map((entry) => (
          <div
            key={entry.method}
            data-method={entry.method}
            className="h-full bg-[var(--method-fg,var(--app-dim))]"
            style={{ width: `${(entry.count / total) * 100}%` }}
            title={`${entry.method} ${entry.count}`}
          />
        ))}
      </div>
      <div className="app-mono flex flex-wrap gap-x-3.5 gap-y-1 text-xs text-[var(--app-dim)]">
        {methods.map((entry) => (
          <span key={entry.method} className="inline-flex items-center gap-1.5">
            <span
              data-method={entry.method}
              className="size-1.5 rounded-[1px] bg-[var(--method-fg,var(--app-dim))]"
            />
            {entry.method}{" "}
            <span className="font-semibold text-[var(--app-text)]">
              {entry.count}
            </span>
          </span>
        ))}
      </div>
    </>
  );
}

// Timestamps are RFC 3339; rows from old imports can carry an empty one,
// which shows as nothing rather than a date.
function formatDate(iso: string): string | null {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return null;
  return date.toLocaleDateString(undefined, {
    day: "numeric",
    month: "short",
    year: "numeric",
  });
}

function plural(count: number, noun: string) {
  return `${count} ${noun}${count === 1 ? "" : "s"}`;
}

function UnlinkDialog({
  name,
  root,
  working,
  error,
  onClose,
  onUnlink,
}: {
  name: string;
  root: string;
  working: boolean;
  error?: string;
  onClose: () => void;
  onUnlink: (remove: boolean) => void;
}) {
  const [remove, setRemove] = useState(false);
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !working) onClose();
      }}
    >
      <DialogContent
        showCloseButton={false}
        className="max-h-[calc(100dvh-2rem)] grid-cols-[minmax(0,1fr)] overflow-y-auto wrap-anywhere sm:max-w-md"
      >
        <DialogHeader>
          <DialogTitle>Unlink “{name}”?</DialogTitle>
          <DialogDescription>
            Keep a copy on this device. If the folder is unavailable, Conductor
            keeps the last loaded copy. Exports may include private values.
          </DialogDescription>
        </DialogHeader>
        <div className="space-y-2 rounded-md border p-3 text-xs">
          <label className="flex cursor-pointer items-center gap-2 font-medium">
            <input
              type="checkbox"
              className="accent-[var(--app-accent)]"
              checked={remove}
              disabled={working}
              onChange={(event) => setRemove(event.target.checked)}
            />
            Also delete the .conductor folder
          </label>
          <code className="block select-text text-muted-foreground">
            {root}/.conductor
          </code>
          {remove ? (
            <p className="text-destructive">
              Permanently deletes all files here, including private values.
              Teammates lose shared files when they pull this deletion.
            </p>
          ) : null}
        </div>
        {error && (
          <p role="alert" className="text-xs text-destructive">
            {error}
          </p>
        )}
        <DialogFooter>
          <Button
            variant="ghost"
            size="sm"
            disabled={working}
            onClick={onClose}
          >
            Cancel
          </Button>
          <Button
            variant={remove ? "destructive" : "default"}
            size="sm"
            disabled={working}
            onClick={() => onUnlink(remove)}
          >
            {working
              ? "Unlinking…"
              : remove
                ? "Unlink and delete folder"
                : "Unlink"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
