import { useRef } from "react";
import {
  Info,
  Keyboard,
  Library,
  Palette,
  Variable,
  X,
  type LucideIcon,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogTitle } from "@/components/ui/dialog";
import { ScrollArea } from "@/components/ui/scroll-area";
import { cn } from "@/lib/utils";
import type { SettingsTab, VariableTarget } from "@/features/types";
import { useWorkspaceStore } from "@/features/workspace/workspaceStore";
import { AboutPane } from "./AboutPane";
import { AppearancePane } from "./AppearancePane";
import { CollectionsPane } from "./CollectionsPane";
import { navigateOptions } from "./SettingsParts";
import { ShortcutsPane } from "./ShortcutsPane";
import { VariablesPane } from "./VariablesPane";

const SETTINGS_TABS: { id: SettingsTab; label: string; icon: LucideIcon }[] = [
  { id: "appearance", label: "Appearance", icon: Palette },
  { id: "collections", label: "Collections", icon: Library },
  { id: "variables", label: "Variables", icon: Variable },
  { id: "shortcuts", label: "Shortcuts", icon: Keyboard },
  { id: "about", label: "About", icon: Info },
];

export function AppSettings({
  open,
  initialTarget,
  onOpenChange,
  tab,
  onTabChange,
  updateCheckRequested,
  consumeUpdateCheck,
}: {
  open: boolean;
  initialTarget?: VariableTarget;
  onOpenChange: (open: boolean) => void;
  tab: SettingsTab;
  onTabChange: (tab: SettingsTab) => void;
  updateCheckRequested: boolean;
  consumeUpdateCheck: () => void;
}) {
  const activeCollectionId = useWorkspaceStore(
    (state) => state.activeCollectionId,
  );
  const selectedTab = useRef<HTMLButtonElement>(null);
  // Opened from a menu or shortcut, not a Radix trigger, so Radix has nothing
  // to return focus to; put it back where the user was.
  const returnFocusTo = useRef<HTMLElement | null>(null);

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        data-settings=""
        showCloseButton={false}
        aria-describedby={undefined}
        // An inline edit (renaming an environment) uses Escape to cancel
        // itself rather than close the dialog.
        onEscapeKeyDown={(event) => {
          if (
            event.target instanceof HTMLElement &&
            event.target.closest("[data-cancel-on-escape]")
          ) {
            event.preventDefault();
          }
        }}
        onOpenAutoFocus={(event) => {
          event.preventDefault();
          returnFocusTo.current =
            document.activeElement instanceof HTMLElement
              ? document.activeElement
              : null;
          selectedTab.current?.focus();
        }}
        onCloseAutoFocus={(event) => {
          event.preventDefault();
          const target = returnFocusTo.current;
          // In chip and syntax modes the URL input exists only while editing,
          // so it is gone by now; land on the URL bar's display instead.
          if (
            target &&
            !target.isConnected &&
            target.matches("[data-url-input]")
          ) {
            document.querySelector<HTMLElement>("[data-url-input]")?.focus();
          } else {
            target?.focus();
          }
        }}
        className="flex h-[min(672px,92vh)] w-[min(1008px,96vw)] max-w-none min-w-0 flex-col gap-0 overflow-hidden border border-[var(--app-line)] bg-[var(--app-bg)] p-0 text-sm ring-0 sm:max-w-none"
        style={{ borderRadius: "var(--app-radius-lg)" }}
      >
        <div className="flex h-10 shrink-0 items-center gap-2 border-b border-[var(--app-line)] bg-[var(--app-panel)] pr-2 pl-4">
          <DialogTitle className="font-[family-name:inherit] text-sm font-semibold">
            Settings
          </DialogTitle>
          <kbd className="app-mono rounded border border-[var(--app-line)] bg-[var(--app-panel-2)] px-1.5 py-0.5 text-[11px] text-[var(--app-dim)]">
            ⌘,
          </kbd>
          <div className="flex-1" />
          <Button
            variant="ghost"
            size="icon"
            className="size-7 text-[var(--app-dim)] hover:text-[var(--app-text)]"
            aria-label="Close settings"
            onClick={() => onOpenChange(false)}
          >
            <X />
          </Button>
        </div>
        <div className="flex min-h-0 flex-1">
          <nav
            onKeyDown={navigateOptions}
            className="w-[clamp(152px,16vw,184px)] shrink-0 overflow-y-auto border-r border-[var(--app-line)] bg-[var(--app-panel)] p-2"
          >
            {SETTINGS_TABS.map((item) => (
              <button
                key={item.id}
                ref={tab === item.id ? selectedTab : undefined}
                className={cn(
                  "mb-1 flex h-8 w-full items-center gap-2 px-2 text-left text-sm font-medium",
                  tab === item.id
                    ? "bg-foreground/8 text-foreground shadow-[inset_2px_0_var(--app-accent)] [&_svg]:text-primary"
                    : "text-muted-foreground hover:bg-muted hover:text-foreground",
                )}
                style={{ borderRadius: "var(--app-radius)" }}
                tabIndex={tab === item.id ? 0 : -1}
                aria-current={tab === item.id ? "page" : undefined}
                onClick={() => onTabChange(item.id)}
              >
                <item.icon className="size-4 shrink-0" />
                {item.label}
              </button>
            ))}
          </nav>
          <ScrollArea key={tab} className="min-w-0 flex-1">
            <div className="p-3 md:p-4 lg:p-6">
              {tab === "appearance" ? <AppearancePane /> : null}
              {tab === "collections" ? <CollectionsPane /> : null}
              {tab === "variables" ? (
                <VariablesPane
                  initialTarget={initialTarget}
                  activeCollectionId={activeCollectionId}
                />
              ) : null}
              {tab === "shortcuts" ? <ShortcutsPane /> : null}
              {tab === "about" ? (
                <AboutPane
                  updateCheckRequested={updateCheckRequested}
                  consumeUpdateCheck={consumeUpdateCheck}
                />
              ) : null}
            </div>
          </ScrollArea>
        </div>
      </DialogContent>
    </Dialog>
  );
}
