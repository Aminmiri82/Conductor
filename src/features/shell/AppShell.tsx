import { lazy, Suspense, useCallback, useEffect, useState } from "react";
import { AlertCircle } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
} from "@/components/ui/resizable";
import { CollectionSidebar } from "@/features/collections/CollectionSidebar";
import { RequestWorkspace } from "@/features/requests/RequestWorkspace";
import { AppTopBar } from "@/features/shell/AppTopBar";
import type { SettingsTab, VariableTarget } from "@/features/types";
import type { SettingsDestination } from "./openSettings";
import { useWorkspaceStore } from "@/features/workspace/workspaceStore";

// Neither is on the first screen. Each loads the first time it opens and then
// stays mounted so its close animation can run.
const AppSettings = lazy(() =>
  import("@/features/settings/AppSettings").then((module) => ({
    default: module.AppSettings,
  })),
);
const OpenRequestDialog = lazy(() =>
  import("@/features/requests/OpenRequestDialog").then((module) => ({
    default: module.OpenRequestDialog,
  })),
);

export function AppShell() {
  const [initialTarget, setInitialTarget] = useState<VariableTarget>();
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsTab, setSettingsTab] = useState<SettingsTab>("appearance");
  const [openRequestOpen, setOpenRequestOpen] = useState(false);
  const [updateCheckRequested, setUpdateCheckRequested] = useState(false);
  const consumeUpdateCheck = useCallback(
    () => setUpdateCheckRequested(false),
    [],
  );
  const settingsOpened = useOpenedOnce(settingsOpen);
  const openRequestOpened = useOpenedOnce(openRequestOpen);
  const sidebarVisible = useWorkspaceStore((state) => state.sidebarVisible);
  const error = useWorkspaceStore((state) => state.error);
  const clearError = useWorkspaceStore((state) => state.clearError);

  useEffect(() => {
    // Settings opens on Appearance; the last tab is not restored. ⌘, while
    // it is open leaves the tab alone.
    function openSettings(event: Event) {
      if (!settingsOpen || event instanceof CustomEvent) {
        const destination =
          event instanceof CustomEvent
            ? (event.detail as SettingsDestination)
            : undefined;
        setSettingsTab(destination?.tab ?? "appearance");
        setInitialTarget(
          destination?.tab === "variables" ? destination.target : undefined,
        );
      }
      setSettingsOpen(true);
    }
    function openRequest() {
      setOpenRequestOpen(true);
    }
    function checkForUpdates() {
      setSettingsTab("about");
      setUpdateCheckRequested(true);
      setSettingsOpen(true);
    }

    window.addEventListener("conductor:open-settings", openSettings);
    window.addEventListener("conductor:open-request", openRequest);
    window.addEventListener("conductor:check-for-updates", checkForUpdates);
    return () => {
      window.removeEventListener("conductor:open-settings", openSettings);
      window.removeEventListener("conductor:open-request", openRequest);
      window.removeEventListener(
        "conductor:check-for-updates",
        checkForUpdates,
      );
    };
  }, [settingsOpen]);

  return (
    <main className="flex h-screen flex-col overflow-hidden bg-[var(--app-bg)] text-[var(--app-text)]">
      <AppTopBar
        onOpenSettings={() =>
          window.dispatchEvent(new Event("conductor:open-settings"))
        }
      />

      {error ? (
        <div
          role="alert"
          className="flex min-h-9 shrink-0 items-center gap-2 border-b border-destructive/30 bg-destructive/10 px-3 py-1 text-xs text-destructive"
        >
          <AlertCircle className="size-4 shrink-0" />
          <span className="app-scroll max-h-20 min-w-0 flex-1 overflow-auto wrap-anywhere whitespace-pre-line">
            {error}
          </span>
          <Button
            variant="ghost"
            size="sm"
            className="h-6 px-2 text-destructive hover:text-destructive"
            onClick={clearError}
          >
            Dismiss
          </Button>
        </div>
      ) : null}

      <div className="min-h-0 flex-1">
        <ResizablePanelGroup orientation="horizontal">
          {sidebarVisible ? (
            <>
              <ResizablePanel
                defaultSize="300px"
                minSize="240px"
                maxSize="460px"
              >
                <CollectionSidebar />
              </ResizablePanel>
              <ResizableHandle className="bg-[var(--app-line)]" />
            </>
          ) : null}
          <ResizablePanel minSize="420px">
            <RequestWorkspace />
          </ResizablePanel>
        </ResizablePanelGroup>
      </div>
      <Suspense>
        {openRequestOpened ? (
          <OpenRequestDialog
            open={openRequestOpen}
            onOpenChange={setOpenRequestOpen}
          />
        ) : null}
        {settingsOpened ? (
          <AppSettings
            open={settingsOpen}
            onOpenChange={(open) => {
              setSettingsOpen(open);
              if (!open)
                window.dispatchEvent(new Event("conductor:variables-closed"));
            }}
            initialTarget={initialTarget}
            tab={settingsTab}
            onTabChange={(tab) => {
              setInitialTarget(undefined);
              setSettingsTab(tab);
            }}
            updateCheckRequested={updateCheckRequested}
            consumeUpdateCheck={consumeUpdateCheck}
          />
        ) : null}
      </Suspense>
    </main>
  );
}

function useOpenedOnce(open: boolean) {
  const [opened, setOpened] = useState(open);
  if (open && !opened) setOpened(true);
  return opened;
}
