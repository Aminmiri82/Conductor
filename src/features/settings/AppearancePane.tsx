import { Check } from "lucide-react";
import type { AppTheme } from "@/features/types";
import { useWorkspaceUiStore } from "@/features/workspace/workspaceUiStore";
import { SectionTitle, SettingRow, Segmented } from "./SettingsParts";

// Colours come from the `[data-theme]` blocks in index.css. A preview card sets
// `data-theme` on itself and reads the same variables the real theme uses.
// `defaultAccent` is the one value kept here: picking a theme resets the
// accent to it.
const THEMES: {
  id: AppTheme;
  name: string;
  mode: string;
  defaultAccent: string;
}[] = [
  {
    id: "softpro",
    name: "Soft Pro",
    mode: "Dark · Default",
    defaultAccent: "#a78bfa",
  },
  {
    id: "conductor",
    name: "Train Conductor",
    mode: "Dark · Bold",
    defaultAccent: "#ffb454",
  },
  {
    id: "brutalist",
    name: "Brutalist",
    mode: "Dark · Mono",
    defaultAccent: "#fff09b",
  },
];

const ACCENTS = [
  { id: "#a78bfa", name: "Purple" },
  { id: "#ffb454", name: "Amber" },
  { id: "#7eedb8", name: "Signal" },
  { id: "#7dd3fc", name: "Sky" },
  { id: "#ff7a6b", name: "Coral" },
  { id: "#e8e8ea", name: "Mono" },
];

export function AppearancePane() {
  const theme = useWorkspaceUiStore((state) => state.workspaceUi.appTheme);
  const accent = useWorkspaceUiStore((state) => state.workspaceUi.accentColor);
  const urlMode = useWorkspaceUiStore(
    (state) => state.workspaceUi.urlDisplayMode,
  );
  const setWorkspacePreference = useWorkspaceUiStore(
    (state) => state.setWorkspacePreference,
  );

  function setTheme(next: (typeof THEMES)[number]) {
    setWorkspacePreference("appTheme", next.id);
    setWorkspacePreference("accentColor", next.defaultAccent);
  }

  return (
    <div>
      <SectionTitle title="Theme" />
      <div className="mb-6 grid grid-cols-1 gap-3 md:grid-cols-3">
        {THEMES.map((item) => (
          <button
            key={item.id}
            aria-pressed={theme === item.id}
            className="min-w-0 overflow-hidden rounded-lg border bg-card text-left hover:border-muted-foreground aria-pressed:border-primary"
            onClick={() => setTheme(item)}
          >
            <ThemePreview theme={item.id} />
            <div className="flex items-center justify-between gap-1 border-t px-3 py-2">
              <div>
                <div className="text-sm font-medium">{item.name}</div>
                <div className="text-xs text-muted-foreground">{item.mode}</div>
              </div>
              {theme === item.id && (
                <Check className="size-4 shrink-0 text-primary" />
              )}
            </div>
          </button>
        ))}
      </div>

      <SectionTitle title="Accent" />
      <div className="mb-6 flex flex-wrap gap-3">
        {ACCENTS.map((item) => (
          <button
            key={item.id}
            aria-pressed={accent === item.id}
            className="group flex w-14 flex-col items-center gap-2 rounded-md text-xs text-muted-foreground hover:text-foreground aria-pressed:text-foreground"
            onClick={() => setWorkspacePreference("accentColor", item.id)}
          >
            <span
              className="grid h-6 w-12 place-items-center rounded-sm text-primary-foreground outline-offset-2 group-hover:outline group-hover:outline-muted-foreground group-aria-pressed:outline group-aria-pressed:outline-primary"
              style={{ background: item.id }}
            >
              {accent === item.id && <Check className="size-4" />}
            </span>
            {item.name}
          </button>
        ))}
      </div>

      <SettingRow
        label="URL bar style"
        hint="How variables appear in request URLs."
      >
        <Segmented
          value={urlMode}
          options={[
            ["flat", "Flat"],
            ["syntax", "Syntax"],
            ["chip", "Chips"],
            ["hybrid", "Hybrid"],
          ]}
          onChange={(value) => setWorkspacePreference("urlDisplayMode", value)}
        />
      </SettingRow>
    </div>
  );
}

// Keep the selection, caption and focus ring in the current theme.
function ThemePreview({ theme }: { theme: AppTheme }) {
  return (
    <div
      data-theme={theme}
      aria-hidden="true"
      className="flex h-24 bg-[var(--app-bg)] text-[var(--app-text)]"
    >
      <div className="flex w-1/3 flex-col gap-2 border-r border-[var(--app-line)] bg-[var(--app-panel)] px-2 py-4">
        <div className="h-1 w-2/3 bg-current opacity-30" />
        <div className="h-1 bg-[var(--app-accent)]" />
        <div className="h-1 w-4/5 bg-current opacity-20" />
        <div className="h-1 w-3/5 bg-current opacity-20" />
      </div>
      <div className="flex flex-1 flex-col gap-2 px-3 py-4">
        <div className="flex h-3 justify-end overflow-hidden rounded-[var(--app-radius)] bg-[var(--app-panel-2)]">
          <div className="w-1/4 bg-[var(--app-accent)]" />
        </div>
        <div className="mt-1 h-1 w-2/5 bg-current opacity-40" />
        <div className="ml-2 h-1 w-3/5 bg-[var(--app-accent)] opacity-70" />
        <div className="ml-2 h-1 w-2/5 bg-current opacity-30" />
      </div>
    </div>
  );
}
