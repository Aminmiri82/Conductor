import { useRef, useState } from "react";
import type {
  EnvironmentSummary,
  PrivateEnvironmentAction,
  VariableEntry,
} from "@/bindings";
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
import {
  refreshAfterAction,
  useWorkspaceStore,
} from "@/features/workspace/workspaceStore";
import { requireVariableSave } from "@/features/variables/autosave";
import { reviewedEnvironmentValues } from "@/features/variables/variableChanges";
import { useVariableMasks } from "@/features/variables/variableMasks";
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
  prepare: () => Promise<boolean>;
  onSaved: (id: string) => Promise<void>;
  onClose: () => void;
}) {
  const nameInput = useRef<HTMLInputElement>(null);
  const [opener] = useState(() => document.activeElement);
  const [name, setName] = useState(
    mode.kind === "copy" ? mode.source.name + " copy" : "",
  );
  const [visibility, setVisibility] = useState<"private" | "public">("private");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const [selected, setSelected] = useState(new Map<string, VariableEntry>());
  const { isMasked } = useVariableMasks();
  const sharing = mode.kind === "share";
  const copying = mode.kind === "copy";
  const local = visibility === "private";
  const eligible = variables.filter((v) => v.key.trim());
  const reviewed = reviewedEnvironmentValues(selected, eligible);
  async function submit() {
    if (saving || !reviewed) return;
    setSaving(true);
    setError("");
    try {
      await requireVariableSave(prepare);
      const label = name.trim();
      let id: string;
      if (sharing) {
        id = await changePrivateEnvironment(collectionId, {
          kind: "share",
          environmentId: mode.source.id,
          name: mode.source.name,
          keys: eligible.map((v) => v.key.trim()),
          values: reviewed,
        });
      } else if (copying) {
        id = local
          ? await changePrivateEnvironment(collectionId, {
              kind: "copy",
              environmentId: mode.source.id,
              name: label,
            })
          : await api.duplicateEnvironment(mode.source.id, label);
      } else {
        id = local
          ? await changePrivateEnvironment(collectionId, {
              kind: "create",
              collectionId,
              name: label,
            })
          : await api.createEnvironment(collectionId, label);
      }
      if (!local && !sharing)
        await useWorkspaceStore.getState().loadEnvironments();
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
      <DialogContent
        className="max-h-[calc(100dvh-2rem)] grid-cols-[minmax(0,1fr)] overflow-y-auto wrap-anywhere sm:max-w-md"
        onOpenAutoFocus={(event) => {
          if (!nameInput.current) return;
          event.preventDefault();
          nameInput.current.focus();
          nameInput.current.select();
        }}
        onCloseAutoFocus={(event) => {
          event.preventDefault();
          if (opener instanceof HTMLElement && opener.isConnected)
            opener.focus();
          else
            document
              .querySelector<HTMLElement>("[data-environment-actions]")
              ?.focus();
        }}
      >
        <DialogHeader>
          <DialogTitle className="pr-6">
            {sharing
              ? `Make “${mode.source.name}” public`
              : copying
                ? "Duplicate environment"
                : "New environment"}
          </DialogTitle>
          <DialogDescription>
            {sharing
              ? "The environment and all variable names will be visible in Git. Unchecked values stay private and appear as blank placeholders."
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
                ["public", "Public"],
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
                    className="size-3.5 shrink-0 accent-primary"
                    disabled={saving}
                    checked={selected.has(v.key)}
                    onChange={(event) => {
                      const next = new Map(selected);
                      if (event.target.checked) next.set(v.key, v);
                      else next.delete(v.key);
                      setSelected(next);
                    }}
                  />
                  <span className="app-mono min-w-0 wrap-anywhere">
                    {v.key}
                    <span className="block text-[var(--app-dim)]">
                      {isMasked(
                        { scope: "environment", environmentId: mode.source.id },
                        v.key,
                        v.sensitive,
                      )
                        ? "••••••"
                        : v.value}
                      {!v.enabled && " (disabled)"}
                    </span>
                  </span>
                </label>
              ))}
              <p className="mt-2 text-[var(--app-dim)]">
                Checked values become enabled, readable defaults in Git,
                including masked values.
              </p>
            </div>
          ) : (
            <>
              <Input
                ref={nameInput}
                aria-label="Environment name"
                placeholder="Environment name"
                value={name}
                onChange={(event) => setName(event.target.value)}
              />
              <p className="text-xs text-[var(--app-dim)]">
                {local
                  ? "The name and all values stay in a Git-ignored .local.json file."
                  : copying
                    ? "Public defaults and private placeholders go in Git. Your overrides stay private."
                    : "The name goes in Git. Values stay private until you publish them."}
              </p>
            </>
          )}
          {!reviewed && (
            <div
              role="alert"
              className="grid justify-items-start gap-2 text-xs text-destructive"
            >
              A checked value changed. Review the current values before
              publishing.
              <Button
                type="button"
                size="sm"
                variant="outline"
                onClick={() => setSelected(new Map())}
              >
                Clear selection
              </Button>
            </div>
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
              disabled={saving || !reviewed || (!sharing && !name.trim())}
            >
              {sharing
                ? "Make public"
                : `Create ${visibility} ${copying ? "copy" : "environment"}`}
            </Button>
          </div>
        </form>
      </DialogContent>
    </Dialog>
  );
}

// A file operation can partially complete before an error. Process queued
// changes in either case so the UI shows what actually reached disk.
export async function changePrivateEnvironment(
  collectionId: string,
  action: PrivateEnvironmentAction,
) {
  try {
    return await api.privateEnvironment(action);
  } finally {
    await refreshAfterAction(collectionId, true);
  }
}
