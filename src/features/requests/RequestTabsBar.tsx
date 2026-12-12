import { X } from "lucide-react";
import { cn } from "@/lib/utils";
import { useWorkspaceStore } from "@/features/workspace/workspaceStore";

export function RequestTabsBar() {
  const tabs = useWorkspaceStore((state) => state.tabs);
  const activeRequestId = useWorkspaceStore((state) => state.activeRequestId);
  const selectRequest = useWorkspaceStore((state) => state.selectRequest);
  const closeRequestTab = useWorkspaceStore((state) => state.closeRequestTab);

  if (!tabs.length) {
    return null;
  }

  return (
    <div className="app-scroll flex h-11 min-w-0 shrink-0 overflow-x-auto border-b bg-card">
      {tabs.map((tab) => {
        const active = tab.requestId === activeRequestId;
        return (
          <div
            key={tab.requestId}
            className={cn(
              "group relative flex min-w-36 max-w-60 items-center border-r text-muted-foreground",
              active
                ? "bg-background text-foreground shadow-[inset_0_2px_var(--app-accent)]"
                : "hover:bg-secondary hover:text-foreground",
            )}
          >
            <button
              type="button"
              className="flex h-full min-w-0 flex-1 items-center gap-2 pl-3 pr-9 text-left text-sm focus-visible:outline-1 focus-visible:-outline-offset-2 focus-visible:outline-ring"
              style={{ textTransform: "var(--app-tab-transform)" }}
              aria-current={active || undefined}
              title={tab.name}
              onClick={() => void selectRequest(tab.requestId)}
            >
              <span
                title={tab.method}
                className="method-badge app-mono max-w-16 shrink-0 truncate px-1 text-[10px] font-semibold leading-4"
                data-method={tab.method}
              >
                {tab.method}
              </span>
              <span className="min-w-0 flex-1 truncate">{tab.name}</span>
              {tab.dirty && <span className="sr-only">Unsaved changes</span>}
            </button>
            <button
              type="button"
              aria-label={`Close ${tab.name}`}
              title="Close tab"
              className="group/close absolute right-2 grid size-5 place-items-center rounded-md text-muted-foreground hover:bg-accent hover:text-foreground focus-visible:outline-1 focus-visible:outline-ring"
              onClick={() => void closeRequestTab(tab.requestId)}
            >
              {tab.dirty && (
                <span className="absolute size-2 rounded-full bg-primary group-hover:opacity-0 group-focus-visible/close:opacity-0" />
              )}
              <X
                className={cn(
                  "size-3.5",
                  (!active || tab.dirty) &&
                    "opacity-0 group-hover:opacity-100 group-focus-visible/close:opacity-100",
                )}
              />
            </button>
          </div>
        );
      })}
    </div>
  );
}
