import {
  type DragEvent,
  type KeyboardEvent,
  memo,
  useEffect,
  useRef,
} from "react";
import { ChevronDown, ChevronRight, Folder, FolderOpen } from "lucide-react";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from "@/components/ui/context-menu";
import { cn } from "@/lib/utils";
import type { CollectionNode } from "@/features/types";
import type { DropIntent, DropTarget } from "./tree";

export const TREE_ROW_HEIGHT = 28;

const revealLabel = navigator.userAgent.includes("Macintosh")
  ? "Reveal in Finder"
  : navigator.userAgent.includes("Windows")
    ? "Show in Explorer"
    : "Show in file manager";

type TreeRowProps = {
  node: CollectionNode;
  depth: number;
  top: number;
  open: boolean;
  active: boolean;
  // Which edge of this row the drag is hovering, if any.
  dropIntent: DropIntent | null;
  // Some node is being dragged anywhere in the tree.
  dragActive: boolean;
  isDragging: boolean;
  // A descendant of the dragged node: dropping here would nest it in itself.
  isInvalidTarget: boolean;
  renaming: boolean;
  onStartRename: (nodeId: string) => void;
  // `null` cancels the rename.
  onFinishRename: (nodeId: string, name: string | null) => void;
  onToggleOpen: (nodeId: string) => void;
  onOpenFolder: (nodeId: string) => void;
  onSelectRequest: (requestId: string) => Promise<void>;
  onCreateRequest: (parentId: string | null, position: number) => Promise<void>;
  onCreateFolder: (parentId: string | null, position: number) => Promise<void>;
  onDuplicateRequest: (requestId: string) => Promise<void>;
  onRequestFile?: (
    requestId: string,
    action: "copy" | "reveal",
  ) => Promise<void>;
  onDeleteNode: (node: CollectionNode) => Promise<void>;
  onBeginDrag: (node: CollectionNode) => void;
  onEndDrag: () => void;
  onSetTarget: (target: DropTarget) => void;
  performDrop: () => Promise<void>;
};

function activateRow(event: KeyboardEvent<HTMLDivElement>) {
  if (event.metaKey || event.ctrlKey || event.altKey || event.repeat) return;
  if (event.key === "Enter" || event.key === " ") {
    event.preventDefault();
    event.currentTarget.click();
  }
}

// Every prop is a primitive, a node object that keeps its identity until it
// changes, or a callback that is stable across renders, so a scroll or a drag
// only re-renders the rows whose own state changed.
export const TreeRow = memo(function TreeRow({
  node,
  depth,
  top,
  open,
  active,
  dropIntent,
  dragActive,
  isDragging,
  isInvalidTarget,
  renaming,
  onStartRename,
  onFinishRename,
  onToggleOpen,
  onOpenFolder,
  onSelectRequest,
  onCreateRequest,
  onCreateFolder,
  onDuplicateRequest,
  onRequestFile,
  onDeleteNode,
  onBeginDrag,
  onEndDrag,
  onSetTarget,
  performDrop,
}: TreeRowProps) {
  const isFolder = node.kind === "folder";
  const showInto = dropIntent === "into";
  // Set when the chosen action opens a rename (Rename, or Add folder).
  const renameOnClose = useRef(false);

  useEffect(() => {
    if (!showInto || !isFolder || open) return;
    const id = window.setTimeout(() => onOpenFolder(node.id), 600);
    return () => window.clearTimeout(id);
  }, [isFolder, node.id, onOpenFolder, open, showInto]);

  const indent = 10 + depth * 16;
  const lineInset = indent + 2;

  function onDragStart(event: DragEvent<HTMLDivElement>) {
    event.dataTransfer.effectAllowed = "move";
    event.dataTransfer.setData("text/plain", node.id);
    onBeginDrag(node);
  }

  function onDragOver(event: DragEvent<HTMLDivElement>) {
    if (!dragActive || isInvalidTarget) return;
    event.preventDefault();
    event.stopPropagation();
    event.dataTransfer.dropEffect = "move";

    const rect = event.currentTarget.getBoundingClientRect();
    const y = event.clientY - rect.top;
    const h = rect.height;

    let intent: DropIntent;
    if (isFolder) {
      if (y < h * 0.3) intent = "before";
      else if (y > h * 0.7) intent = "after";
      else intent = "into";
    } else {
      intent = y < h * 0.5 ? "before" : "after";
    }

    if (dropIntent !== intent) {
      onSetTarget({ kind: "node", nodeId: node.id, intent });
    }
  }

  function onDrop(event: DragEvent<HTMLDivElement>) {
    event.preventDefault();
    event.stopPropagation();
    void performDrop();
  }

  return (
    <div
      className="absolute left-0 right-0"
      style={{ top, height: TREE_ROW_HEIGHT }}
    >
      {dropIntent === "before" ? (
        <DropLine inset={lineInset} position="top" />
      ) : null}
      <ContextMenu>
        <ContextMenuTrigger asChild>
          <div
            role="button"
            tabIndex={0}
            aria-expanded={isFolder ? open : undefined}
            aria-current={active || undefined}
            title={node.name}
            onKeyDown={activateRow}
            data-sidebar-request-id={
              node.kind === "request" ? node.requestId : undefined
            }
            draggable={!renaming}
            onDragStart={onDragStart}
            onDragEnd={onEndDrag}
            onDragOver={onDragOver}
            onDrop={onDrop}
            className={cn(
              "relative flex h-full w-full select-none items-center gap-1.5 pr-2 text-left text-sm focus-visible:outline-1 focus-visible:outline-ring",
              isFolder && "font-medium",
              active
                ? "bg-foreground/8 text-foreground shadow-[inset_2px_0_var(--app-accent)]"
                : "text-foreground/85 hover:bg-secondary hover:text-foreground",
              isDragging && "opacity-40",
              showInto &&
                "bg-[color-mix(in_oklab,var(--app-accent)_10%,transparent)] text-[var(--app-text)] ring-1 ring-[var(--app-accent)]",
            )}
            style={{ paddingLeft: indent }}
            onClick={() => {
              if (renaming) return;
              if (isFolder) {
                onToggleOpen(node.id);
              } else {
                void onSelectRequest(node.requestId);
              }
            }}
          >
            {isFolder ? (
              <span className="flex w-11 shrink-0 items-center justify-between px-1 text-muted-foreground">
                {open ? (
                  <ChevronDown className="size-3.5" />
                ) : (
                  <ChevronRight className="size-3.5" />
                )}
                {open ? (
                  <FolderOpen className="size-4" />
                ) : (
                  <Folder className="size-4" />
                )}
              </span>
            ) : (
              <span
                title={node.method}
                className="method-label app-mono min-w-11 max-w-16 shrink-0 truncate px-0.5 text-left text-[11px] font-semibold leading-4"
                data-method={node.method}
              >
                {node.method}
              </span>
            )}
            {renaming ? (
              <input
                data-rename-input
                autoFocus
                defaultValue={node.name}
                aria-label="Folder name"
                className="h-5 min-w-0 flex-1 border border-[var(--app-accent)] bg-[var(--app-panel-2)] px-1 text-sm text-foreground outline-none"
                style={{ borderRadius: "var(--app-radius)" }}
                onFocus={(event) => event.currentTarget.select()}
                onClick={(event) => event.stopPropagation()}
                onKeyDown={(event) => {
                  event.stopPropagation();
                  if (event.key === "Enter") event.currentTarget.blur();
                  if (event.key === "Escape") onFinishRename(node.id, null);
                }}
                onBlur={(event) =>
                  onFinishRename(node.id, event.currentTarget.value)
                }
              />
            ) : (
              <span className="min-w-0 flex-1 truncate">{node.name}</span>
            )}
          </div>
        </ContextMenuTrigger>
        <ContextMenuContent
          className="w-44"
          onCloseAutoFocus={(event) => {
            if (!renameOnClose.current) return;
            renameOnClose.current = false;
            focusRenameInput(event);
          }}
        >
          {isFolder ? (
            <>
              <ContextMenuItem
                onSelect={() =>
                  void onCreateRequest(node.id, node.children.length)
                }
              >
                Add request
              </ContextMenuItem>
              <ContextMenuItem
                onSelect={() => {
                  renameOnClose.current = true;
                  void onCreateFolder(node.id, node.children.length);
                }}
              >
                Add folder
              </ContextMenuItem>
              <ContextMenuItem
                onSelect={() => {
                  renameOnClose.current = true;
                  onStartRename(node.id);
                }}
              >
                Rename folder
              </ContextMenuItem>
              <ContextMenuSeparator />
              <ContextMenuItem
                variant="destructive"
                onSelect={() => void onDeleteNode(node)}
              >
                Delete folder
              </ContextMenuItem>
            </>
          ) : (
            <>
              <ContextMenuItem
                onSelect={() => void onDuplicateRequest(node.requestId)}
              >
                Duplicate request
              </ContextMenuItem>
              {onRequestFile && (
                <>
                  <ContextMenuSeparator />
                  <ContextMenuItem
                    onSelect={() =>
                      void onRequestFile(node.requestId, "reveal")
                    }
                  >
                    {revealLabel}
                  </ContextMenuItem>
                  <ContextMenuItem
                    onSelect={() => void onRequestFile(node.requestId, "copy")}
                  >
                    Copy file path
                  </ContextMenuItem>
                </>
              )}
              <ContextMenuSeparator />
              <ContextMenuItem
                variant="destructive"
                onSelect={() => void onDeleteNode(node)}
              >
                Delete request
              </ContextMenuItem>
            </>
          )}
        </ContextMenuContent>
      </ContextMenu>
      {dropIntent === "after" ? (
        <DropLine inset={lineInset} position="bottom" />
      ) : null}
    </div>
  );
});

// A menu that opens a rename must not hand focus back to its trigger on close:
// that blurs the rename input, which saves it. The input may mount before the
// menu finishes closing (when the menu's focus trap keeps it from focusing
// itself) or after (when it autofocuses), so take focus here if it exists.
export function focusRenameInput(event: Event) {
  event.preventDefault();
  document.querySelector<HTMLInputElement>("[data-rename-input]")?.focus();
}

function DropLine({
  inset,
  position,
}: {
  inset: number;
  position: "top" | "bottom";
}) {
  return (
    <div
      aria-hidden
      className={cn(
        "pointer-events-none absolute right-2 z-20 h-0.5 rounded-full bg-[var(--app-accent)]",
        position === "top" ? "-top-px" : "-bottom-px",
      )}
      style={{ left: inset }}
    >
      <span className="absolute -left-1 top-1/2 block size-2 -translate-y-1/2 rounded-full bg-[var(--app-accent)] ring-2 ring-[color-mix(in_oklab,var(--app-accent)_25%,transparent)]" />
    </div>
  );
}

export function RootEndDropZone({
  top,
  dragActive,
  active,
  onSetTarget,
  performDrop,
}: {
  top: number;
  dragActive: boolean;
  // The drag is hovering this zone.
  active: boolean;
  onSetTarget: (target: DropTarget) => void;
  performDrop: () => Promise<void>;
}) {
  if (!dragActive) {
    return (
      <div
        aria-hidden
        className="absolute h-2"
        style={{ top, left: 0, right: 0 }}
      />
    );
  }

  return (
    <div
      onDragOver={(event) => {
        event.preventDefault();
        event.stopPropagation();
        event.dataTransfer.dropEffect = "move";
        if (!active) onSetTarget({ kind: "root-end" });
      }}
      onDrop={(event) => {
        event.preventDefault();
        event.stopPropagation();
        void performDrop();
      }}
      className={cn(
        "absolute mx-1 mt-1 flex h-7 items-center justify-center border border-dashed text-[10px] uppercase tracking-[0.08em] transition-colors",
        active
          ? "border-[var(--app-accent)] bg-[color-mix(in_oklab,var(--app-accent)_10%,transparent)] text-[var(--app-accent)]"
          : "border-[var(--app-line)] text-[var(--app-dim)]/60",
      )}
      style={{ top, left: 0, right: 0, borderRadius: "var(--app-radius)" }}
    >
      Move to root
    </div>
  );
}
