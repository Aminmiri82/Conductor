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
    <div className="flex h-10 shrink-0 items-center gap-2 border-b bg-card px-2">
      <div className="flex min-w-0 items-center gap-2">
        <Button
          variant="ghost"
          size="icon-sm"
          className="text-muted-foreground"
          onClick={toggleSidebar}
          aria-label="Toggle sidebar"
          aria-pressed={sidebarVisible}
          title="Toggle sidebar (⌘B)"
        >
          {sidebarVisible ? <PanelLeftClose /> : <PanelLeftOpen />}
        </Button>
        <div className="truncate text-xs font-semibold tracking-[var(--app-brand-tracking)] [text-transform:var(--app-brand-transform)]">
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
          size="sm"
          className="w-fit max-w-52 min-w-0 border-transparent text-xs text-muted-foreground hover:text-foreground dark:bg-transparent"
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
        size="icon-sm"
        className="text-muted-foreground"
        onClick={onOpenSettings}
        aria-label="Settings"
        title="Settings (⌘,)"
      >
        <Settings />
      </Button>
    </div>
  );
}
