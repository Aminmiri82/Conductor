import { useEffect, useState } from "react";
import type { SharePreview, SharedVariableChange } from "@/bindings";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import type { PublicEdit } from "./VariableActions";
import { useVariableMasks } from "./variableMasks";
import { requireVariableSave } from "./autosave";
import { api } from "@/lib/tauri";

export function SharedVariableDialog({
  edit,
  onClose,
  prepare,
}: {
  edit: PublicEdit;
  onClose: () => void;
  prepare: () => Promise<boolean>;
}) {
  const [opener] = useState(() => document.activeElement);
  const { isMasked } = useVariableMasks();
  const [revealed, setRevealed] = useState(false);
  const { target, key: variableKey } = edit;
  const promoting = edit.kind === "makePublic";
  const removing = edit.kind === "remove";
  const makingPrivate = edit.kind === "makePrivate";
  const [preview, setPreview] = useState<SharePreview>();
  const [confirmed, setConfirmed] = useState(false);
  const title = promoting
    ? "Make public"
    : makingPrivate
      ? "Make private"
      : "Remove public value";
  const [error, setError] = useState<string>();
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    if (!promoting) return;
    let open = true;
    async function load(key: string) {
      await requireVariableSave(prepare);
      if (!open) return;
      const result = await api.previewVariableShare(target, key);
      if (!open) return;
      if (result.value !== edit.value) {
        setError(
          "The saved value differs from this row. Refresh and review it before sharing.",
        );
        return;
      }
      setPreview(result);
    }
    void load(variableKey).catch((error: unknown) => {
      if (open) setError(String(error));
    });
    return () => {
      open = false;
    };
  }, [target, variableKey, edit.value, promoting, prepare]);

  const masked = isMasked(target, variableKey, preview?.sensitive ?? false);
  let change: SharedVariableChange | undefined;
  if (promoting) {
    if (preview && confirmed) change = { kind: "makeShared", preview };
  } else if (makingPrivate) {
    change = { kind: "makePrivate", previous: edit.value };
  } else {
    change = { kind: "remove", previous: edit.value };
  }

  async function save(change: SharedVariableChange) {
    setSaving(true);
    setError(undefined);
    try {
      if (!promoting) await requireVariableSave(prepare);
      const refresh = await api.saveSharedVariable(target, variableKey, change);
      const { applyRepositoryRefresh } =
        await import("@/features/workspace/repositoryWorkspace");
      await applyRepositoryRefresh(refresh);
      onClose();
    } catch (error) {
      setError(String(error));
    } finally {
      setSaving(false);
    }
  }

  return (
    <Dialog open onOpenChange={(open) => !open && !saving && onClose()}>
      <DialogContent
        showCloseButton={false}
        onCloseAutoFocus={(event) => {
          event.preventDefault();
          if (opener instanceof HTMLElement) opener.focus();
        }}
        className="max-h-[calc(100dvh-2rem)] grid-cols-[minmax(0,1fr)] overflow-y-auto wrap-anywhere sm:max-w-md"
      >
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription>
            {promoting ? (
              <>
                Make <strong>{variableKey}</strong> the public default for this{" "}
                {target.scope}. Anyone with repository access can read it once
                committed. This removes your local override.
              </>
            ) : makingPrivate ? (
              <>
                Move <strong>{variableKey}</strong> to your local file and leave
                a blank placeholder in the shared {target.scope} file. This
                won’t erase the previous value from Git history.
              </>
            ) : (
              <>
                Remove <strong>{variableKey}</strong> from the shared{" "}
                {target.scope} file? Everyone who pulls this change loses the
                public default. Private overrides and Git history are unchanged.
              </>
            )}
          </DialogDescription>
        </DialogHeader>
        <form
          className="grid gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            if (change && !saving) void save(change);
          }}
        >
          {promoting ? (
            preview ? (
              <div className="space-y-3 text-xs">
                <div className="space-y-1">
                  <p className="text-muted-foreground">Destination</p>
                  <code className="block select-text">
                    {preview.destination}
                  </code>
                </div>
                {preview.previous !== null && (
                  <p>This replaces the existing public default.</p>
                )}
                {!preview.enabled && (
                  <p>Sharing enables this value for everyone.</p>
                )}
                <div className="space-y-1">
                  <p className="text-muted-foreground">Value to share</p>
                  <pre className="max-h-32 overflow-auto rounded-md border bg-muted/40 p-2 whitespace-pre-wrap select-text">
                    {masked && !revealed
                      ? "••••••"
                      : preview.value || "(empty string)"}
                  </pre>
                  {masked && (
                    <Button
                      variant="outline"
                      type="button"
                      size="sm"
                      onClick={() => setRevealed(!revealed)}
                    >
                      {revealed ? "Hide value" : "Reveal value"}
                    </Button>
                  )}
                </div>
                <label className="flex items-start gap-2">
                  <input
                    type="checkbox"
                    className="mt-0.5 accent-[var(--app-accent)]"
                    checked={confirmed}
                    onChange={(event) => setConfirmed(event.target.checked)}
                  />
                  {preview.required
                    ? "Replace the blank placeholder with this public value. I confirm this value is safe to share."
                    : "I confirm this value can be made public in the repository."}
                </label>
              </div>
            ) : (
              !error && (
                <p role="status" className="text-xs">
                  Checking the saved value…
                </p>
              )
            )
          ) : null}
          {error ? (
            <p role="alert" className="text-xs text-destructive">
              {error}
            </p>
          ) : null}
          <div className="flex justify-end gap-2">
            <Button
              type="button"
              variant="outline"
              onClick={onClose}
              disabled={saving}
            >
              Cancel
            </Button>
            <Button
              type="submit"
              variant={removing ? "destructive" : "default"}
              disabled={!change || saving}
            >
              {title}
            </Button>
          </div>
        </form>
      </DialogContent>
    </Dialog>
  );
}
