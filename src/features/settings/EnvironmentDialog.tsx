import { useState } from "react";
import type { EnvironmentSummary, VariableEntry } from "@/bindings";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { api } from "@/lib/tauri";
import { Segmented } from "./SettingsParts";

export type EnvironmentDialogMode =
  | { kind: "create" }
  | { kind: "copy"; source: EnvironmentSummary }
  | { kind: "share"; source: EnvironmentSummary };

export function EnvironmentDialog({
  mode,
  collectionId,
  variables,
  prepare,
  onSaved,
  onClose,
}: {
  mode: EnvironmentDialogMode;
  collectionId: string;
  variables: VariableEntry[];
  prepare: () => Promise<void>;
  onSaved: (id: string) => Promise<void>;
  onClose: () => void;
}) {
  const [name, setName] = useState(
    mode.kind === "copy" ? mode.source.name + " copy" : "",
  );
  const [visibility, setVisibility] = useState<"private" | "shared">("private");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const [selected, setSelected] = useState(new Set<string>());
  const sharing = mode.kind === "share";
  const copying = mode.kind === "copy";
  const local = visibility === "private";
  const eligible = variables.filter((v) => v.key.trim());
  async function submit() {
    if (saving) return;
    setSaving(true);
    setError("");
    try {
      await prepare();
      const label = name.trim();
      let id: string;
      if (mode.kind === "share") {
        id = await api.privateEnvironment({
          kind: "share",
          environmentId: mode.source.id,
          name: mode.source.name,
          values: Object.fromEntries(
            eligible
              .filter((v) => selected.has(v.key))
              .map((v) => [v.key, v.value]),
          ),
        });
      } else if (mode.kind === "copy") {
        id = local
          ? await api.privateEnvironment({
              kind: "copy",
              environmentId: mode.source.id,
              name: label,
            })
          : await api.duplicateEnvironment(mode.source.id, label);
      } else {
        id = local
          ? await api.privateEnvironment({
              kind: "create",
              collectionId,
              name: label,
            })
          : await api.createEnvironment(collectionId, label);
      }
      await onSaved(id);
      onClose();
    } catch (e) {
      setError(String(e));
      setSaving(false);
    }
  }
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !saving) onClose();
      }}
    >
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>
            {sharing
              ? `Make “${mode.source.name}” shared`
              : copying
                ? "Duplicate environment"
                : "New environment"}
          </DialogTitle>
          <DialogDescription>
            {sharing
              ? "The environment name and checked values will be visible in Git. Other values stay local."
              : copying
                ? "Choose a name for the copy. The original stays unchanged."
                : "Choose where this environment belongs."}
          </DialogDescription>
        </DialogHeader>
        {!sharing && !(copying && mode.source.privateFile) ? (
          <div className="flex">
            <Segmented
              value={visibility}
              options={[
                ["private", "Private"],
                ["shared", "Shared"],
              ]}
              onChange={setVisibility}
            />
          </div>
        ) : null}
        <form
          className="grid min-w-0 gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            void submit();
          }}
        >
          {sharing ? (
            <div className="max-h-60 overflow-y-auto text-xs">
              {eligible.map((v) => (
                <label
                  key={v.key}
                  className="flex cursor-pointer items-center gap-3 border-b border-[var(--app-line)] py-2"
                >
                  <input
                    type="checkbox"
                    checked={selected.has(v.key)}
                    onChange={(event) => {
                      const next = new Set(selected);
                      if (event.target.checked) next.add(v.key);
                      else next.delete(v.key);
                      setSelected(next);
                    }}
                  />
                  <span className="min-w-0 break-all">
                    {v.key}
                    <span className="block text-[var(--app-dim)]">
                      {v.sensitive ? "••••••" : v.value}
                      {!v.enabled && " (disabled)"}
                    </span>
                  </span>
                </label>
              ))}
              <p className="mt-2 text-[var(--app-dim)]">
                Checked values become enabled, readable defaults in Git,
                including masked values. Leave everything unchecked to share
                only the name.
              </p>
            </div>
          ) : (
            <>
              <Input
                aria-label="Environment name"
                placeholder="Environment name"
                value={name}
                onChange={(event) => setName(event.target.value)}
              />
              <p className="text-xs text-[var(--app-dim)]">
                {local
                  ? "The name and all values stay in a Git-ignored .local.json file."
                  : copying
                    ? "Shared defaults and required keys go in Git. Your overrides stay local."
                    : "The name goes in Git. Values stay local until you share them."}
              </p>
            </>
          )}
          {error ? (
            <p role="alert" className="text-xs break-words text-destructive">
              {error}
            </p>
          ) : null}
          <div className="flex justify-end gap-2">
            <Button
              type="button"
              variant="ghost"
              disabled={saving}
              onClick={onClose}
            >
              Cancel
            </Button>
            <Button
              type="submit"
              disabled={saving || (!sharing && !name.trim())}
            >
              {sharing
                ? "Make shared"
                : copying
                  ? local
                    ? "Create private copy"
                    : "Create shared copy"
                  : local
                    ? "Create private environment"
                    : "Create shared environment"}
            </Button>
          </div>
        </form>
      </DialogContent>
    </Dialog>
  );
}
