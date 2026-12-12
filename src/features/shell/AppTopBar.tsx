import {
  Globe,
  Lock,
  PanelLeftClose,
  PanelLeftOpen,
  Settings,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  useActiveEnvironment,
  useUnavailableEnvironment,
  useWorkspaceStore,
} from "@/features/workspace/workspaceStore";

export function AppTopBar({ onOpenSettings }: { onOpenSettings: () => void }) {
  const sidebarVisible = useWorkspaceStore((state) => state.sidebarVisible);
  const toggleSidebar = useWorkspaceStore((state) => state.toggleSidebar);
  const activeCollectionId = useWorkspaceStore(
    (state) => state.activeCollectionId,
  );
  const allEnvironments = useWorkspaceStore((state) => state.environments);
  const environments = allEnvironments.filter(
    (environment) => environment.collectionId === activeCollectionId,
  );
  const activeEnvironmentId = useActiveEnvironment(activeCollectionId)?.id;
  const unavailable = useUnavailableEnvironment(activeCollectionId);
  const selectEnvironment = useWorkspaceStore(
    (state) => state.selectEnvironment,
  );

  return (
    <div className="flex h-11 shrink-0 items-center gap-3 border-b border-[var(--app-line)] bg-[var(--app-panel)] px-3">
      <div className="flex min-w-0 items-center gap-2">
        <Button
          variant="ghost"
          size="icon"
          className="size-7 text-[var(--app-dim)] hover:text-[var(--app-text)]"
          onClick={toggleSidebar}
          title="Toggle sidebar"
        >
          {sidebarVisible ? <PanelLeftClose /> : <PanelLeftOpen />}
        </Button>
        {/* The theme's CSS sets the font; these two variables set the casing. */}
        <div className="truncate text-sm font-semibold tracking-[var(--app-brand-tracking)] [text-transform:var(--app-tab-transform)]">
          Conductor
        </div>
      </div>
      <div className="flex-1" />
      <Select
        value={
          unavailable ? "__missing__" : (activeEnvironmentId ?? "__none__")
        }
        onValueChange={(value) => {
          if (!activeCollectionId) return;
          void selectEnvironment(
            activeCollectionId,
            value === "__none__" ? null : value,
          );
        }}
        disabled={!activeCollectionId}
      >
        <SelectTrigger
          aria-label="Active environment"
          className="h-8 w-52 border-[var(--app-line)] bg-[var(--app-panel-2)] text-xs"
        >
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {unavailable && (
            <SelectItem disabled value="__missing__">
              Environment unavailable
            </SelectItem>
          )}
          <SelectItem value="__none__">No environment</SelectItem>
          {environments.map((environment) => (
            <SelectItem key={environment.id} value={environment.id}>
              {environment.privateFile ? (
                <Lock className="size-3.5" aria-label="Private" />
              ) : environment.sharedFile ? (
                <Globe className="size-3.5" aria-label="Public" />
              ) : null}
              <span className="truncate">{environment.name}</span>
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      <Button
        variant="ghost"
        size="icon"
        className="size-7 border border-[var(--app-line)] text-[var(--app-dim)] hover:text-[var(--app-text)]"
        style={{ borderRadius: "var(--app-radius)" }}
        onClick={onOpenSettings}
        title="Settings"
      >
        <Settings className="size-3.5" />
      </Button>
    </div>
  );
}
