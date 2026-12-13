import { confirm, open } from "@tauri-apps/plugin-dialog";
import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { openSettings } from "@/features/shell/openSettings";
import { RepositoryIcon } from "./RepositoryIcon";
import { FolderOpen, Import, Plus, RefreshCw } from "lucide-react";
import { api } from "@/lib/tauri";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type { CollectionNode } from "@/features/types";
import { useWorkspaceStore } from "@/features/workspace/workspaceStore";
import {
  focusRenameInput,
  RootEndDropZone,
  TREE_ROW_HEIGHT,
  TreeRow,
} from "./TreeRow";
import {
  collectNodeIds,
  findNodeById,
  flattenVisibleNodes,
  resolveDrop,
  type DropTarget,
} from "./tree";

const TREE_OVERSCAN = 8;

// Not on the first screen; loads the first time it opens.
const NewCollectionDialog = lazy(() =>
  import("./NewCollectionDialog").then((module) => ({
    default: module.NewCollectionDialog,
  })),
);

const RepositoryCreateDialog = lazy(() => import("./RepositoryCreateDialog"));

export function CollectionSidebar() {
  const scrollRef = useRef<HTMLDivElement>(null);
  const collections = useWorkspaceStore((state) => state.collections);
  const tree = useWorkspaceStore((state) => state.tree);
  const activeCollectionId = useWorkspaceStore(
    (state) => state.activeCollectionId,
  );
  const activeCollection = collections.find(
    (collection) => collection.id === activeCollectionId,
  );
  const repository = activeCollection?.repository;
  const [issueSummary, ...issueDetails] = repository?.issue?.split("\n") ?? [];
  const openRepository = useWorkspaceStore((state) => state.openRepository);
  const relinkRepository = useWorkspaceStore((state) => state.relinkRepository);
  const refreshing = useWorkspaceStore((state) => state.refreshingRepositories);
  const refreshRepositories = useWorkspaceStore(
    (state) => state.refreshRepositories,
  );
  const activeRequestId = useWorkspaceStore((state) => state.activeRequestId);
  const selectCollection = useWorkspaceStore((state) => state.selectCollection);
  const selectRequest = useWorkspaceStore((state) => state.selectRequest);
  const pickAndImportCollection = useWorkspaceStore(
    (state) => state.pickAndImportCollection,
  );
  const setError = useWorkspaceStore((state) => state.setError);
  const clearError = useWorkspaceStore((state) => state.clearError);
  const createRequestIn = useWorkspaceStore((state) => state.createRequestIn);
  const createFolderIn = useWorkspaceStore((state) => state.createFolderIn);
  const renameFolder = useWorkspaceStore((state) => state.renameFolder);
  const pendingRenameId = useWorkspaceStore((state) => state.pendingRenameId);
  const clearPendingRename = useWorkspaceStore(
    (state) => state.clearPendingRename,
  );
  const duplicateRequest = useWorkspaceStore((state) => state.duplicateRequest);
  const deleteNode = useWorkspaceStore((state) => state.deleteNode);
  const moveNode = useWorkspaceStore((state) => state.moveNode);

  const [drag, setDrag] = useState<{
    source: CollectionNode;
    descendantIds: ReadonlySet<string>;
  } | null>(null);
  const [target, setTargetState] = useState<DropTarget>(null);
  const [openIds, setOpenIds] = useState<Set<string>>(() => new Set());
  const [renamingId, setRenamingId] = useState<string | null>(null);
  // Read by the stable finish callback: Escape clears the rename, and the
  // input's blur as it unmounts must not then save it.
  const renamingIdRef = useRef<string | null>(null);
  const renameOnMenuClose = useRef(false);
  const [newCollectionOpen, setNewCollectionOpen] = useState(false);
  const [newCollectionOpened, setNewCollectionOpened] = useState(false);
  const [repositoryToCreate, setRepositoryToCreate] = useState<string>();
  const pickingRepository = useRef(false);
  // First and last row touching the viewport. The scroll position itself lives
  // in refs; state only changes when a row enters or leaves, not on every
  // scroll event.
  const [visibleRows, setVisibleRows] = useState({ first: 0, last: 0 });
  const scrollTopRef = useRef(0);
  // Mirrors `drag` and `target` so the drop handlers can stay referentially
  // stable and keep the memoized rows from re-rendering.
  const dragRef = useRef<{ source: CollectionNode | null; target: DropTarget }>(
    {
      source: null,
      target: null,
    },
  );

  const visibleNodes = useMemo(
    () => flattenVisibleNodes(tree, openIds),
    [openIds, tree],
  );
  const dragActive = drag !== null;
  const rootDropHeight = dragActive ? 32 : 8;
  const totalTreeHeight =
    visibleNodes.length * TREE_ROW_HEIGHT + rootDropHeight;
  const startIndex = Math.max(0, visibleRows.first - TREE_OVERSCAN);
  const endIndex = Math.min(
    visibleNodes.length,
    visibleRows.last + TREE_OVERSCAN,
  );
  const renderedNodes = visibleNodes.slice(startIndex, endIndex);

  const toggleOpen = useCallback((nodeId: string) => {
    setOpenIds((current) => {
      const next = new Set(current);
      if (next.has(nodeId)) {
        next.delete(nodeId);
      } else {
        next.add(nodeId);
      }
      return next;
    });
  }, []);

  const openFolder = useCallback((nodeId: string) => {
    setOpenIds((current) => {
      if (current.has(nodeId)) return current;
      const next = new Set(current);
      next.add(nodeId);
      return next;
    });
  }, []);

  const startRename = useCallback((nodeId: string) => {
    renamingIdRef.current = nodeId;
    setRenamingId(nodeId);
  }, []);

  const finishRename = useCallback(
    (nodeId: string, name: string | null) => {
      if (renamingIdRef.current !== nodeId) return;
      renamingIdRef.current = null;
      setRenamingId(null);
      const trimmed = name?.trim();
      const current = findNodeById(useWorkspaceStore.getState().tree, nodeId);
      if (!trimmed || trimmed === current?.name) return;
      void renameFolder(nodeId, trimmed);
    },
    [renameFolder],
  );

  // A new folder opens straight into rename, since it starts as "New Folder".
  const createFolderAndRename = useCallback(
    async (parentId: string | null, position: number) => {
      const nodeId = await createFolderIn(parentId, position);
      if (!nodeId) return;
      if (parentId) openFolder(parentId);
      startRename(nodeId);
    },
    [createFolderIn, openFolder, startRename],
  );

  useEffect(() => {
    if (!pendingRenameId) return;
    clearPendingRename();
    const parentId = findNodeById(
      useWorkspaceStore.getState().tree,
      pendingRenameId,
    )?.parentId;
    if (parentId) openFolder(parentId);
    startRename(pendingRenameId);
  }, [pendingRenameId, clearPendingRename, openFolder, startRename]);

  const syncVisibleRows = useCallback(() => {
    const element = scrollRef.current;
    if (!element) return;
    const top = scrollTopRef.current;
    const first = Math.floor(top / TREE_ROW_HEIGHT);
    const last = Math.ceil((top + element.clientHeight) / TREE_ROW_HEIGHT);
    setVisibleRows((current) =>
      current.first === first && current.last === last
        ? current
        : { first, last },
    );
  }, []);

  useLayoutEffect(() => {
    const element = scrollRef.current;
    if (!element) return;

    scrollTopRef.current = element.scrollTop;
    syncVisibleRows();
    const observer = new ResizeObserver(syncVisibleRows);
    observer.observe(element);
    return () => observer.disconnect();
  }, [syncVisibleRows]);

  const setTarget = useCallback((next: DropTarget) => {
    dragRef.current.target = next;
    setTargetState(next);
  }, []);

  const beginDrag = useCallback((node: CollectionNode) => {
    dragRef.current = { source: node, target: null };
    setDrag({ source: node, descendantIds: collectNodeIds(node) });
    setTargetState(null);
  }, []);

  const endDrag = useCallback(() => {
    dragRef.current = { source: null, target: null };
    setDrag(null);
    setTargetState(null);
  }, []);

  function openNewCollection() {
    setNewCollectionOpened(true);
    setNewCollectionOpen(true);
  }

  const requestFile = useCallback(
    async (requestId: string, action: "copy" | "reveal") => {
      clearError();
      try {
        if (action === "reveal") {
          await api.revealRequestFile(requestId);
          return;
        }
        // WebKit requires the write to start inside the menu gesture,
        // before the path arrives over IPC.
        if (typeof ClipboardItem !== "undefined" && navigator.clipboard.write) {
          const path = api.requestFilePath(requestId);
          await navigator.clipboard.write([
            new ClipboardItem({ "text/plain": path }),
          ]);
        } else {
          await navigator.clipboard.writeText(
            await api.requestFilePath(requestId),
          );
        }
      } catch (error) {
        setError(error);
      }
    },
    [clearError, setError],
  );

  async function pickCollectionFile() {
    clearError();
    try {
      await pickAndImportCollection();
    } catch (error) {
      setError(error);
    }
  }

  async function pickRepository(relinkCollectionId?: string) {
    if (pickingRepository.current) return;
    pickingRepository.current = true;
    clearError();
    try {
      const root = await open({
        directory: true,
        multiple: false,
        title: relinkCollectionId ? "Relink folder" : "Open from folder",
      });
      if (!root) return;
      if (relinkCollectionId) {
        await relinkRepository(relinkCollectionId, root);
      } else if (await api.inspectRepository(root)) {
        await openRepository(root, { kind: "open" });
      } else {
        setRepositoryToCreate(root);
      }
    } catch (error) {
      setError(error);
    } finally {
      pickingRepository.current = false;
    }
  }

  const performDrop = useCallback(async () => {
    const { source, target: dropTarget } = dragRef.current;
    endDrag();
    if (!source) return;
    const placement = resolveDrop(
      useWorkspaceStore.getState().tree,
      source,
      dropTarget,
    );
    if (placement) {
      await moveNode(source, placement.parentId, placement.position);
    }
  }, [endDrag, moveNode]);

  const confirmDeleteNode = useCallback(
    async (node: CollectionNode) => {
      const message =
        node.kind === "folder"
          ? `Delete folder "${node.name}" and everything inside it?`
          : `Delete request "${node.name}"?`;
      if (!(await confirm(message, { kind: "warning" }))) return;
      await deleteNode(node);
    },
    [deleteNode],
  );

  return (
    <aside className="flex h-full min-h-0 flex-col bg-card">
      <div className="space-y-1 border-b px-3 pt-1 pb-2">
        <div className="-mr-1 flex h-7 items-center">
          <div className="mr-auto text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">
            Collections
          </div>
          {collections.length > 0 && (
            <>
              <Button
                variant="ghost"
                size="icon-sm"
                className="text-muted-foreground"
                onClick={() => void pickCollectionFile()}
                title="Import Postman collection"
              >
                <Import className="size-4" />
              </Button>
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    className="text-muted-foreground"
                    title="Collection actions"
                    aria-label="Collection actions"
                  >
                    <Plus className="size-4" />
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent
                  align="end"
                  className="w-52"
                  onCloseAutoFocus={(event) => {
                    if (!renameOnMenuClose.current) return;
                    renameOnMenuClose.current = false;
                    focusRenameInput(event);
                  }}
                >
                  <DropdownMenuItem
                    disabled={!activeCollectionId}
                    onSelect={() => void createRequestIn(null, tree.length)}
                  >
                    Add request
                  </DropdownMenuItem>
                  <DropdownMenuItem
                    disabled={!activeCollectionId}
                    onSelect={() => {
                      renameOnMenuClose.current = true;
                      void createFolderAndRename(null, tree.length);
                    }}
                  >
                    Add folder
                  </DropdownMenuItem>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem onSelect={openNewCollection}>
                    New collection
                  </DropdownMenuItem>
                  <DropdownMenuItem onSelect={() => void pickRepository()}>
                    Open from folder…
                  </DropdownMenuItem>
                  {activeCollectionId && (
                    <DropdownMenuItem
                      onSelect={() => openSettings({ tab: "collections" })}
                    >
                      {repository ? "Manage linked folder…" : "Link to folder…"}
                    </DropdownMenuItem>
                  )}
                  {repository && activeCollectionId ? (
                    <>
                      <DropdownMenuItem
                        onSelect={() => void refreshRepositories()}
                      >
                        Refresh from folder
                      </DropdownMenuItem>
                      <DropdownMenuItem
                        onSelect={() => void pickRepository(activeCollectionId)}
                      >
                        Locate linked folder…
                      </DropdownMenuItem>
                    </>
                  ) : null}
                </DropdownMenuContent>
              </DropdownMenu>
            </>
          )}
        </div>
        {collections.length > 0 && (
          <Select
            value={activeCollectionId}
            onValueChange={(value) => void selectCollection(value)}
          >
            <SelectTrigger
              aria-label="Active collection"
              title={activeCollection?.name}
              size="sm"
              className="w-full min-w-0 bg-secondary text-sm font-medium"
            >
              <SelectValue placeholder="No collection" />
            </SelectTrigger>
            <SelectContent>
              {collections.map((collection) => (
                <SelectItem key={collection.id} value={collection.id}>
                  {collection.repository && <RepositoryIcon />}
                  <span className="truncate">{collection.name}</span>
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        )}
        {repository ? (
          <div className="space-y-1">
            <div className="flex items-center gap-1">
              <button
                type="button"
                className="min-w-0 flex-1 truncate text-left text-xs text-[var(--app-dim)] hover:text-[var(--app-text)]"
                title="Manage linked folder"
                onClick={() => openSettings({ tab: "collections" })}
                aria-label="Manage linked folder"
              >
                <span
                  role="status"
                  className={repository.issue ? "text-amber-300" : undefined}
                >
                  {refreshing
                    ? "Refreshing…"
                    : repository.usingCache
                      ? "Showing last loaded copy"
                      : repository.issue
                        ? "Needs attention"
                        : "Up to date"}
                </span>
              </button>
              <Button
                size="icon"
                variant="ghost"
                className="size-7 text-muted-foreground"
                disabled={refreshing}
                title="Refresh from folder"
                aria-label="Refresh from folder"
                onClick={() => void refreshRepositories()}
              >
                <RefreshCw className="size-4" />
              </Button>
            </div>
            {repository.issue ? (
              <details className="group/issue text-xs text-amber-200">
                <summary className="cursor-pointer list-inside truncate group-open/issue:wrap-anywhere group-open/issue:whitespace-normal">
                  {issueSummary}
                </summary>
                {issueDetails.length > 0 && (
                  <p className="app-scroll max-h-28 overflow-auto py-1 wrap-anywhere whitespace-pre-line">
                    {issueDetails.join("\n")}
                  </p>
                )}
                {repository.usingCache && activeCollectionId ? (
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => void pickRepository(activeCollectionId)}
                  >
                    Locate linked folder…
                  </Button>
                ) : (
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={refreshing}
                    onClick={() => void refreshRepositories()}
                  >
                    Retry
                  </Button>
                )}
              </details>
            ) : null}
          </div>
        ) : null}
      </div>

      <div
        ref={scrollRef}
        className={cn(
          "app-scroll min-h-0 flex-1 overflow-auto",
          tree.length ? "py-1" : "p-2",
        )}
        onScroll={(event) => {
          scrollTopRef.current = event.currentTarget.scrollTop;
          syncVisibleRows();
        }}
        onDragLeave={(event) => {
          if (event.currentTarget.contains(event.relatedTarget as Node)) return;
          setTarget(null);
        }}
      >
        {tree.length ? (
          <div className="relative" style={{ height: totalTreeHeight }}>
            {renderedNodes.map((item, index) => (
              <TreeRow
                key={item.node.id}
                node={item.node}
                depth={item.depth}
                top={(startIndex + index) * TREE_ROW_HEIGHT}
                open={openIds.has(item.node.id)}
                active={
                  item.node.kind === "request" &&
                  item.node.requestId === activeRequestId
                }
                dropIntent={
                  target?.kind === "node" && target.nodeId === item.node.id
                    ? target.intent
                    : null
                }
                dragActive={dragActive}
                isDragging={drag?.source.id === item.node.id}
                isInvalidTarget={drag?.descendantIds.has(item.node.id) ?? false}
                renaming={renamingId === item.node.id}
                onStartRename={startRename}
                onFinishRename={finishRename}
                onToggleOpen={toggleOpen}
                onOpenFolder={openFolder}
                onSelectRequest={selectRequest}
                onCreateRequest={createRequestIn}
                onCreateFolder={createFolderAndRename}
                onDuplicateRequest={duplicateRequest}
                onRequestFile={repository ? requestFile : undefined}
                onDeleteNode={confirmDeleteNode}
                onBeginDrag={beginDrag}
                onEndDrag={endDrag}
                onSetTarget={setTarget}
                performDrop={performDrop}
              />
            ))}
            <RootEndDropZone
              top={visibleNodes.length * TREE_ROW_HEIGHT}
              dragActive={dragActive}
              active={target?.kind === "root-end"}
              onSetTarget={setTarget}
              performDrop={performDrop}
            />
          </div>
        ) : activeCollectionId ? (
          <div className="space-y-3 px-2 py-6 text-center text-xs text-muted-foreground">
            <Button
              variant="outline"
              size="sm"
              onClick={() => void createRequestIn(null, 0)}
            >
              <Plus className="size-4" />
              Add request
            </Button>
          </div>
        ) : (
          <div className="flex flex-col gap-1">
            <Button
              variant="ghost"
              className="justify-start gap-2"
              onClick={openNewCollection}
            >
              <Plus className="text-muted-foreground" />
              New collection
            </Button>
            <Button
              variant="ghost"
              className="justify-start gap-2"
              onClick={() => void pickCollectionFile()}
            >
              <Import className="text-muted-foreground" />
              Import from Postman
            </Button>
            <Button
              variant="ghost"
              className="justify-start gap-2"
              onClick={() => void pickRepository()}
            >
              <FolderOpen className="text-muted-foreground" />
              Open from folder…
            </Button>
          </div>
        )}
      </div>
      <Suspense>
        {repositoryToCreate ? (
          <Suspense>
            <RepositoryCreateDialog
              root={repositoryToCreate}
              onClose={() => setRepositoryToCreate(undefined)}
            />
          </Suspense>
        ) : null}
        {newCollectionOpened ? (
          <NewCollectionDialog
            open={newCollectionOpen}
            onOpenChange={setNewCollectionOpen}
          />
        ) : null}
      </Suspense>
    </aside>
  );
}
