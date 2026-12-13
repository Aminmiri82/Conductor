import { RepositoryIcon } from "@/features/collections/RepositoryIcon";
import { confirm } from "@tauri-apps/plugin-dialog";
import {
  type ChangeEvent,
  type ReactNode,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  Copy,
  Ellipsis,
  Lock,
  Globe,
  Pencil,
  Plus,
  Trash2,
  Upload,
} from "lucide-react";
import {
  CellInput,
  CheckboxCell,
  HeaderRow,
  Row,
  TableFrame,
} from "@/components/EditableTable";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuShortcut,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  EnvironmentDialog,
  changePrivateEnvironment,
  type EnvironmentDialogMode,
} from "./EnvironmentDialog";
import { api } from "@/lib/tauri";
import { cn } from "@/lib/utils";
import type {
  VariableEntry,
  VariableScope,
  VariableTarget,
} from "@/features/types";
import {
  createAutosaver,
  trackVariableAutosave,
  requireVariableSave,
  VARIABLE_AUTOSAVE,
} from "@/features/variables/autosave";
import { SaveState } from "@/features/variables/SaveState";
import {
  diffVariables,
  duplicateKeys,
  normalizeVariables,
} from "@/features/variables/variableChanges";
import { useSaveVariables } from "@/features/variables/useSaveVariables";
import { SharedVariableDialog } from "@/features/variables/SharedVariableDialog";
import { MaskButton } from "@/features/variables/MaskButton";
import { useVariableMasks } from "@/features/variables/variableMasks";
import {
  VariableActions,
  type PublicEdit,
} from "@/features/variables/VariableActions";
import { VariableOrigin } from "@/features/variables/VariableOrigin";
import {
  refreshAfterAction,
  useActiveEnvironment,
  useWorkspaceStore,
} from "@/features/workspace/workspaceStore";
import {
  drawerAction,
  EditableTitle,
  ListDrawer,
  Segmented,
  SectionTitle,
} from "./SettingsParts";

const pickerClass =
  "h-8 w-44 border-[var(--app-line)] bg-[var(--app-panel-2)] text-xs";

/**
 * The table being edited: what is stored for its target (`saved`) and what
 * the table shows (`rows`). Kept in a ref so a save started for one target
 * never writes another target's rows.
 */
type Session = {
  target: VariableTarget;
  repositoryBacked: boolean;
  saved: VariableEntry[];
  rows: VariableEntry[];
  needsReload: boolean;
  autosaver: ReturnType<typeof createAutosaver>;
};

type Renaming = { environmentId: string; at: "title" | "drawer" };

export function VariablesPane({
  activeCollectionId,
  initialTarget,
}: {
  initialTarget?: VariableTarget;
  activeCollectionId?: string;
}) {
  const collections = useWorkspaceStore((state) => state.collections);
  const allEnvironments = useWorkspaceStore((state) => state.environments);
  const selectEnvironment = useWorkspaceStore(
    (state) => state.selectEnvironment,
  );
  const loadEnvironments = useWorkspaceStore((state) => state.loadEnvironments);
  const importEnvironment = useWorkspaceStore(
    (state) => state.importEnvironment,
  );
  const [scope, setScope] = useState<VariableScope>(
    initialTarget?.scope ??
      (activeCollectionId || collections[0] ? "environment" : "global"),
  );
  const [pickedCollectionId, setPickedCollectionId] = useState(() => {
    if (initialTarget?.scope === "collection")
      return initialTarget.collectionId;
    if (initialTarget?.scope === "environment") {
      return allEnvironments.find(
        (item) => item.id === initialTarget.environmentId,
      )?.collectionId;
    }
    return activeCollectionId;
  });
  const selectedCollectionId = pickedCollectionId ?? collections[0]?.id ?? "";
  const selectedCollection = collections.find(
    (collection) => collection.id === selectedCollectionId,
  );
  const linked = Boolean(selectedCollection?.repository);
  const activeEnvironmentId = useActiveEnvironment(selectedCollectionId)?.id;
  const environments = allEnvironments.filter(
    (environment) => environment.collectionId === selectedCollectionId,
  );
  const [pickedEnvironmentId, setPickedEnvironmentId] = useState(
    initialTarget?.scope === "environment" ? initialTarget.environmentId : "",
  );
  // Viewing an environment here does not make it active. When the pick is
  // gone (another collection, or deleted), show the collection's active
  // environment, or its first one.
  const selectedEnvironment =
    environments.find(
      (environment) => environment.id === pickedEnvironmentId,
    ) ??
    environments.find(
      (environment) => environment.id === activeEnvironmentId,
    ) ??
    environments[0];
  const selectedEnvironmentId = selectedEnvironment?.id ?? "";
  const privateFile =
    scope === "environment" ? selectedEnvironment?.privateFile : undefined;
  const sharedFile =
    scope === "collection"
      ? "variables/collection/collection.json"
      : selectedEnvironment?.sharedFile;
  const localFile =
    privateFile ?? sharedFile?.replace(/\.json$/, ".local.json");
  const [dialog, setDialog] = useState<EnvironmentDialogMode>();
  const [moving, setMoving] = useState(false);
  const repositoryBacked = linked && scope !== "global";
  const repositoryVersion = useWorkspaceStore((state) =>
    repositoryBacked
      ? state.repositoryCollectionVersions.get(selectedCollectionId)
      : undefined,
  );
  const [variables, setVariables] = useState<VariableEntry[]>([]);
  const {
    status,
    setStatus,
    save: saveVariables,
    error: saveError,
  } = useSaveVariables();
  const { isMasked, setMasked } = useVariableMasks();
  const [sharedEdit, setSharedEdit] = useState<PublicEdit>();
  const focusRequired = useRef(Boolean(initialTarget));
  const session = useRef<Session | null>(null);
  // The row whose key field takes focus after the next render: a row just
  // added or duplicated, or the one that takes a deleted row's place.
  const focusRow = useRef<number | null>(null);
  // The environment being renamed, in the heading or in its drawer row.
  const [renaming, setRenaming] = useState<Renaming | null>(null);
  const environmentInputRef = useRef<HTMLInputElement>(null);

  async function persist(current: Session) {
    // Rust rejects a table with a key twice; the rows show the clash and the
    // save waits until it is resolved.
    if (duplicateKeys(current.rows).size) return false;
    const rows = current.rows;
    const changes = diffVariables(current.saved, rows);
    const isShown = () => session.current === current;
    if (changes.upserts.length || changes.deletes.length) {
      const sent = normalizeVariables(rows);
      const updatedKeys = new Set(changes.upserts.map((row) => row.key));
      const baseline = current.repositoryBacked
        ? current.saved.filter((row) => updatedKeys.has(row.key))
        : undefined;
      const result = await saveVariables([
        { target: current.target, ...changes, baseline },
      ]);
      if (!result) return false;
      current.saved = sent;
      current.needsReload ||= result.needsReload;
    }
    if (!current.needsReload || !isShown()) return;
    try {
      const loaded = await api.listVariables(current.target);
      if (!isShown() || current.rows !== rows) return;
      current.needsReload = false;
      current.saved = loaded;
      current.rows = [...loaded, ...rows.filter((row) => !row.key.trim())];
      setVariables(current.rows);
    } catch (error) {
      if (isShown()) useWorkspaceStore.getState().setError(error);
    }
  }

  const flush = useCallback(
    () => session.current?.autosaver.flush() ?? Promise.resolve(true),
    [],
  );

  // Null until the scope has the collection or environment it needs.
  const target = useMemo((): VariableTarget | null => {
    if (scope === "global") return { scope };
    if (scope === "collection") {
      return selectedCollectionId
        ? { scope, collectionId: selectedCollectionId }
        : null;
    }
    return selectedEnvironmentId
      ? { scope, environmentId: selectedEnvironmentId }
      : null;
  }, [scope, selectedCollectionId, selectedEnvironmentId]);

  useEffect(() => {
    let mounted = true;
    session.current = null;
    setStatus("idle");
    setVariables([]);
    if (!target) return;
    let stop: (() => void) | undefined;
    api.listVariables(target).then(
      (rows) => {
        if (!mounted) return;
        const current: Session = {
          target,
          repositoryBacked,
          saved: rows,
          rows,
          needsReload: false,
          autosaver: createAutosaver(() => persist(current), VARIABLE_AUTOSAVE),
        };
        session.current = current;
        stop = trackVariableAutosave(current.autosaver);
        setVariables(rows);
      },
      (error) => {
        if (mounted) useWorkspaceStore.getState().setError(error);
      },
    );
    return () => {
      mounted = false;
      stop?.();
    };
    // persist reads only the captured session, refs and stable setters.
    // oxlint-disable-next-line react/exhaustive-deps
  }, [target, repositoryBacked, setStatus]);

  useEffect(() => {
    if (repositoryVersion === undefined) return;
    const current = session.current;
    if (!current || current.target !== target) return;
    let mounted = true;
    async function reload() {
      await requireVariableSave(flush);
      if (!mounted || !current) return;
      const { upserts, deletes } = diffVariables(current.saved, current.rows);
      if (upserts.length || deletes.length) return;
      const before = current.rows;
      const rows = await api.listVariables(current.target);
      if (!mounted || session.current !== current || current.rows !== before)
        return;
      current.needsReload = false;
      current.rows = rows;
      current.saved = rows;
      setVariables(rows);
    }
    void reload().catch((error) => {
      if (mounted) useWorkspaceStore.getState().setError(error);
    });
    return () => {
      mounted = false;
    };
  }, [flush, repositoryVersion, target]);

  function edit(rows: VariableEntry[], when: "typing" | "now") {
    setVariables(rows);
    if (!session.current) return;
    session.current.rows = rows;
    if (when === "now") void flush();
    else session.current.autosaver.schedule();
  }

  function updateVariable(
    index: number,
    patch: Partial<VariableEntry>,
    when: "typing" | "now",
  ) {
    const rows = session.current?.rows ?? variables;
    edit(
      rows.map((variable, i) =>
        i === index ? { ...variable, ...patch } : variable,
      ),
      when,
    );
  }

  function removeVariable(index: number, refocus = false) {
    const rows = session.current?.rows ?? variables;
    const row = rows[index];
    if (!row || row.presentation?.removal === "none") return;
    if (refocus && rows.length > 1) {
      focusRow.current = Math.min(index, rows.length - 2);
    }
    edit(
      rows.filter((_, i) => i !== index),
      "now",
    );
  }

  // The copy keeps the key, so it shows as a clash until it is renamed; its
  // key is selected for that.
  function duplicateVariable(index: number) {
    const rows = session.current?.rows ?? variables;
    const copy = rows[index];
    if (!copy) return;
    focusRow.current = index + 1;
    edit(
      [
        ...rows.slice(0, index + 1),
        {
          key: copy.key,
          value: copy.value,
          enabled: copy.enabled,
          sensitive: copy.sensitive,
        },
        ...rows.slice(index + 1),
      ],
      "typing",
    );
  }

  function addVariable() {
    if (!target) return;
    const rows = session.current?.rows ?? variables;
    focusRow.current = rows.length;
    edit(
      [...rows, { key: "", value: "", enabled: true, sensitive: false }],
      "typing",
    );
  }

  useEffect(() => {
    if (focusRequired.current && variables.length) {
      focusRequired.current = false;
      const input =
        document.querySelector<HTMLInputElement>(
          "input[data-missing-secret]",
        ) ??
        document.querySelector<HTMLInputElement>(
          "input[data-variable-index]:not([readonly])",
        );
      input?.focus();
      return;
    }
    const index = focusRow.current;
    if (index === null) return;
    focusRow.current = null;
    const input = document.querySelector<HTMLInputElement>(
      `input[data-variable-index="${index}"]`,
    );
    input?.focus();
    input?.select();
  });

  // While this pane is open, ⌘N, ⌘⇧N and ⌘D act on variables instead of
  // requests (see hotkeys.ts), and ⌘I and ⌘⌫ are handled here. Read through a
  // ref so the listeners see the current table.
  const shortcuts = {
    new: addVariable,
    newEnvironment: () => {
      if (scope === "environment") void createEnvironment();
    },
    duplicateEnvironment: () => {
      if (scope === "environment" && selectedEnvironmentId) {
        void duplicateSelectedEnvironment();
      }
    },
    duplicate: () => {
      const index = focusedVariableIndex();
      if (index !== undefined) duplicateVariable(index);
    },
    remove: () => {
      const index = focusedVariableIndex();
      if (index !== undefined) removeVariable(index, true);
    },
    import: () => {
      if (scope === "environment" && selectedCollectionId) {
        environmentInputRef.current?.click();
      }
    },
  };
  const dialogOpen = useRef(false);
  const shortcutsRef = useRef(shortcuts);
  useEffect(() => {
    dialogOpen.current = Boolean(dialog || sharedEdit);
    shortcutsRef.current = shortcuts;
  });
  useEffect(() => {
    const claims = [
      ["conductor:new", "new"],
      ["conductor:new-folder", "newEnvironment"],
      ["conductor:duplicate", "duplicate"],
    ] as const;
    const listeners = claims.map(([name, action]) => {
      const listener = (event: Event) => {
        event.preventDefault();
        if (!dialogOpen.current) shortcutsRef.current[action]();
      };
      window.addEventListener(name, listener);
      return () => window.removeEventListener(name, listener);
    });
    function onKeyDown(event: KeyboardEvent) {
      if (dialogOpen.current || !(event.metaKey || event.ctrlKey)) return;
      const key = event.key.toLowerCase();
      // ⌘⇧D is not a menu shortcut, so it arrives here rather than through
      // hotkeys.ts.
      if (event.shiftKey) {
        if (key === "d") {
          event.preventDefault();
          shortcutsRef.current.duplicateEnvironment();
        }
        return;
      }
      if (key === "i") {
        event.preventDefault();
        shortcutsRef.current.import();
      }
      // In a variable's field this replaces "delete to line start".
      if (
        (key === "backspace" || key === "delete") &&
        focusedVariableIndex() !== undefined
      ) {
        event.preventDefault();
        shortcutsRef.current.remove();
      }
    }
    window.addEventListener("keydown", onKeyDown);
    return () => {
      listeners.forEach((dispose) => dispose());
      window.removeEventListener("keydown", onKeyDown);
    };
  }, []);

  function chooseEnvironment(environmentId: string) {
    setRenaming(null);
    setPickedEnvironmentId(environmentId);
  }

  function startRename(environmentId: string, at: Renaming["at"]) {
    setRenaming({ environmentId, at });
  }

  // Moving or renaming files changes the device preference key.
  function keepMaskedValues(from: string, to: string, rows: VariableEntry[]) {
    const source = { scope: "environment", environmentId: from } as const;
    for (const row of rows) {
      if (isMasked(source, row.key, row.sensitive)) {
        setMasked({ scope: "environment", environmentId: to }, row.key, true);
      }
    }
  }

  async function finishRename(environmentId: string, draft: string | null) {
    // A field that closes because another rename started (a new environment
    // made while this one was being named) must not end that one.
    setRenaming((current) =>
      current?.environmentId === environmentId ? null : current,
    );
    const name = draft?.trim();
    const current = environments.find((e) => e.id === environmentId)?.name;
    if (!name || name === current) return;
    try {
      await requireVariableSave(flush);
      let renamedId: string;
      try {
        renamedId = await api.renameEnvironment(environmentId, name);
        if (renamedId !== environmentId) {
          const rows =
            selectedEnvironmentId === environmentId
              ? variables
              : await api.listVariables({
                  scope: "environment",
                  environmentId: renamedId,
                });
          keepMaskedValues(environmentId, renamedId, rows);
        }
      } finally {
        if (linked) await refreshAfterAction(selectedCollectionId, true);
      }
      if (!linked) await loadEnvironments();
      if (renamedId !== environmentId) {
        if (selectedEnvironmentId === environmentId)
          chooseEnvironment(renamedId);
        if (activeEnvironmentId === environmentId)
          await selectEnvironment(selectedCollectionId, renamedId);
      }
    } catch (error) {
      useWorkspaceStore.getState().setError(error);
    }
  }

  async function createEnvironment() {
    if (!selectedCollectionId) return;
    if (linked) {
      setDialog({ kind: "create" });
      return;
    }
    try {
      const environmentId = await api.createEnvironment(
        selectedCollectionId,
        "New environment",
      );
      await loadEnvironments();
      chooseEnvironment(environmentId);
      startRename(environmentId, "title");
    } catch (error) {
      useWorkspaceStore.getState().setError(error);
    }
  }

  async function showEnvironment(id: string, replace = false) {
    chooseEnvironment(id);
    if (replace && activeEnvironmentId === selectedEnvironmentId)
      await selectEnvironment(selectedCollectionId, id);
  }

  async function makePrivate() {
    if (moving || !selectedEnvironment) return;
    setMoving(true);
    try {
      if (
        !(await confirm(
          `Make “${selectedEnvironment.name}” private? Conductor will save your current values in ${localFile} and remove ${sharedFile}. Committing the deletion removes it for teammates. Earlier values remain in Git history.`,
          { kind: "warning", okLabel: "Make private", cancelLabel: "Cancel" },
        ))
      )
        return;
      await requireVariableSave(flush);
      const id = await changePrivateEnvironment(selectedCollectionId, {
        kind: "move",
        environmentId: selectedEnvironment.id,
      });
      keepMaskedValues(selectedEnvironment.id, id, variables);
      await showEnvironment(id, true);
    } catch (error) {
      useWorkspaceStore.getState().setError(error);
    } finally {
      setMoving(false);
    }
  }

  async function duplicateSelectedEnvironment() {
    if (!selectedEnvironment) return;
    if (linked) {
      setDialog({ kind: "copy", source: selectedEnvironment });
      return;
    }
    try {
      // The copy must include edits still waiting to save.
      await requireVariableSave(flush);
      const environmentId = await api.duplicateEnvironment(
        selectedEnvironmentId,
      );
      await loadEnvironments();
      chooseEnvironment(environmentId);
      startRename(environmentId, "title");
    } catch (error) {
      useWorkspaceStore.getState().setError(error);
    }
  }

  async function onEnvironmentFileChange(event: ChangeEvent<HTMLInputElement>) {
    const file = event.target.files?.[0];
    if (!file || !selectedCollectionId) return;
    const text = await file.text();
    await importEnvironment(selectedCollectionId, text, file.name);
    setScope("environment");
    event.target.value = "";
  }

  // The selection falls back on its own when the selected one goes; see
  // `selectedEnvironment`.
  async function deleteEnvironment(deletedId: string) {
    const { name, privateFile: file } =
      environments.find((e) => e.id === deletedId) ?? {};
    const confirmed = await confirm(
      file
        ? `Delete .conductor/${file}? This deletes its local values.`
        : linked
          ? `Delete environment "${name}"? This removes the public file and all private values on this device.`
          : `Delete environment "${name}"?`,
      { kind: "warning" },
    );
    if (!confirmed) return;
    try {
      await requireVariableSave(flush);
      try {
        await api.deleteEnvironment(deletedId);
      } finally {
        if (linked) await refreshAfterAction(selectedCollectionId, true);
      }
      if (!linked) await loadEnvironments();
      // Deleting the active environment leaves the collection with none
      // active rather than activating another one.
      if (deletedId === activeEnvironmentId) {
        await selectEnvironment(selectedCollectionId, null);
      }
    } catch (error) {
      useWorkspaceStore.getState().setError(error);
    }
  }

  const duplicates = duplicateKeys(variables);
  const selectedCollectionName = selectedCollection?.name;

  const newVariableButton = (
    <Button
      variant="ghost"
      className="h-7 shrink-0 gap-1 border border-input px-2 text-xs text-foreground/85"
      title="New variable (⌘N)"
      aria-label="New variable"
      onClick={addVariable}
    >
      <Plus className="size-4" /> Variable <Kbd>⌘N</Kbd>
    </Button>
  );

  const table = target ? (
    <TableFrame className="bg-[var(--app-panel)]">
      <div
        className="grid min-w-72 grid-cols-[24px_minmax(0,.8fr)_minmax(0,1.4fr)_auto]"
        onBlur={() => void flush()}
      >
        {variables.length > 0 && (
          <HeaderRow columns="grid-cols-subgrid" className="col-span-full">
            <span>
              <span className="sr-only">Enabled</span>
            </span>
            <span className="px-2">Key</span>
            <span className="px-2">Value</span>
            <span />
          </HeaderRow>
        )}
        {variables.map((variable, index) => {
          const duplicate = duplicates.has(variable.key.trim());
          const masked = isMasked(
            target,
            variable.key.trim(),
            variable.sensitive,
          );
          const missingSecret = variable.origin === "missingSecret";
          const unfilled = missingSecret && !variable.value;
          return (
            <Row
              key={index}
              columns="grid-cols-subgrid"
              className="col-span-full"
            >
              {unfilled ? (
                <div />
              ) : (
                <CheckboxCell
                  label={`Enable ${variable.key || "variable " + (index + 1)}`}
                  checked={variable.enabled}
                  onChange={(enabled) =>
                    updateVariable(index, { enabled }, "now")
                  }
                />
              )}
              <CellInput
                data-variable-index={index}
                className={cn(
                  !unfilled &&
                    !variable.enabled &&
                    "text-[var(--app-dim)] line-through",
                  "truncate px-2 focus:text-clip md:text-xs",
                  duplicate && "text-destructive",
                )}
                value={variable.key}
                aria-label={`Variable key ${index + 1}`}
                placeholder="Key"
                title={
                  duplicate ? `${variable.key} is used twice` : variable.key
                }
                readOnly={variable.presentation?.fixedKey}
                onChange={(event) =>
                  updateVariable(index, { key: event.target.value }, "typing")
                }
              />
              <div className="min-w-0">
                <CellInput
                  data-variable-index={index}
                  className={cn(
                    !unfilled &&
                      !variable.enabled &&
                      "text-[var(--app-dim)] line-through",
                    "px-2 md:text-xs",
                    variable.origin && "h-6",
                  )}
                  data-missing-secret={unfilled || undefined}
                  type={masked ? "password" : "text"}
                  value={variable.value}
                  aria-label={
                    variable.key ? `Value for ${variable.key}` : "Value"
                  }
                  placeholder={
                    missingSecret
                      ? "Enter private value"
                      : repositoryBacked
                        ? "Private value"
                        : "Value"
                  }
                  onChange={(event) =>
                    updateVariable(
                      index,
                      {
                        value: event.target.value,
                        enabled: missingSecret || variable.enabled,
                      },
                      "typing",
                    )
                  }
                />
                {variable.origin ? (
                  <div className="-mt-1 px-2 pb-1 leading-none">
                    <VariableOrigin variable={variable} />
                  </div>
                ) : null}
              </div>
              <div className="flex items-center justify-end gap-0.5 pr-1">
                <MaskButton
                  name={variable.key.trim()}
                  masked={masked}
                  onChange={(masked) =>
                    setMasked(target, variable.key.trim(), masked)
                  }
                />
                <VariableActions
                  variable={variable}
                  target={target}
                  privateEnvironment={Boolean(privateFile) || duplicate}
                  onEdit={setSharedEdit}
                  onRemove={() => removeVariable(index)}
                />
              </div>
            </Row>
          );
        })}
      </div>
      {variables.length ? null : (
        <div className="px-3 py-8 text-center text-xs text-muted-foreground">
          No variables yet. Press <Kbd>⌘N</Kbd> to add one.
        </div>
      )}
    </TableFrame>
  ) : null;

  return (
    <div>
      <SectionTitle
        title="Variables"
        sub="Environment values override collection values, which override globals. Masking only affects this device."
      />
      <div className="mb-4 flex flex-wrap items-center gap-2">
        <Segmented
          value={scope}
          options={[
            ["environment", "Environment"],
            ["collection", "Collection"],
            ["global", "Global"],
          ]}
          onChange={setScope}
        />
        {/* Collection scope picks its collection from the list below. */}
        {scope === "environment" && collections.length ? (
          <Select
            value={selectedCollectionId}
            onValueChange={setPickedCollectionId}
          >
            <SelectTrigger
              className={pickerClass}
              aria-label="Collection"
              title={selectedCollectionName}
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {collections.map((collection) => (
                <SelectItem key={collection.id} value={collection.id}>
                  {collection.repository && <RepositoryIcon />}
                  <span className="truncate">{collection.name}</span>
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        ) : null}
        <div className="ml-auto flex min-w-0 items-center gap-3 wrap-anywhere">
          <SaveState
            status={status}
            duplicate={[...duplicates][0]}
            onRetry={() => void flush()}
          />
          <input
            ref={environmentInputRef}
            type="file"
            accept="application/json,.json,.env,text/plain"
            className="hidden"
            onChange={(event) => void onEnvironmentFileChange(event)}
          />
        </div>
      </div>
      {status === "failed" && saveError ? (
        <p role="alert" className="mb-3 text-xs text-destructive">
          {saveError}
        </p>
      ) : null}
      {repositoryBacked && target ? (
        <div className="mb-3 flex flex-wrap gap-x-4 gap-y-1 text-xs text-[var(--app-dim)]">
          {sharedFile && (
            <span className="truncate" title={`.conductor/${sharedFile}`}>
              Public · <code>{sharedFile}</code>
            </span>
          )}
          <span className="truncate" title={`.conductor/${localFile}`}>
            {privateFile ? "Private environment" : "Private overrides"} ·{" "}
            <code>{localFile}</code>
          </span>
        </div>
      ) : null}
      {dialog ? (
        <EnvironmentDialog
          mode={dialog}
          collectionId={selectedCollectionId}
          variables={variables}
          prepare={flush}
          onClose={() => setDialog(undefined)}
          onSaved={(id) => showEnvironment(id, dialog.kind === "share")}
        />
      ) : null}
      {sharedEdit ? (
        <SharedVariableDialog
          edit={sharedEdit}
          prepare={flush}
          onClose={() => setSharedEdit(undefined)}
        />
      ) : null}
      {scope === "global" ? (
        <>
          <div className="mb-3 -ml-2 flex min-h-8 flex-wrap items-center gap-2">
            <EditableTitle name="Globals" label="Globals" />
            {newVariableButton}
          </div>
          {table}
        </>
      ) : null}
      {scope !== "global" && !collections.length ? (
        <div className="border-t px-4 py-12 text-center text-sm text-muted-foreground">
          Create or import a collection to add collection and environment
          variables.
        </div>
      ) : null}
      {scope === "environment" && collections.length ? (
        environments.length ? (
          <div className="grid grid-cols-1 min-[52rem]:grid-cols-[184px_minmax(0,1fr)] gap-4">
            <ListDrawer
              title="Environments"
              items={environments.map((environment) => ({
                id: environment.id,
                name: environment.name,
                badge: environment.privateFile ? (
                  <Lock
                    aria-label="Private"
                    className="size-3 shrink-0 text-[var(--app-dim)]"
                  />
                ) : undefined,
                markTitle:
                  environment.id === activeEnvironmentId
                    ? "Active for sending"
                    : undefined,
              }))}
              selectedId={selectedEnvironmentId}
              onSelect={chooseEnvironment}
              itemActions={[
                {
                  label: "Rename",
                  icon: <Pencil />,
                  run: (id) => startRename(id, "drawer"),
                },
                {
                  label: "Delete",
                  icon: <Trash2 />,
                  destructive: true,
                  run: (id) => void deleteEnvironment(id),
                },
              ]}
              editingId={
                renaming?.at === "drawer" ? renaming.environmentId : undefined
              }
              editLabel="Environment name"
              onFinishEdit={(id, name) => void finishRename(id, name)}
              createTitle="New environment (⌘⇧N)"
              onCreate={() => void createEnvironment()}
              actions={
                <Button
                  variant="ghost"
                  size="icon"
                  className={drawerAction}
                  title="Import a Postman environment or .env file (⌘I)"
                  aria-label="Import environment"
                  onClick={() => environmentInputRef.current?.click()}
                >
                  <Upload className="size-4" />
                </Button>
              }
            />
            {selectedEnvironment ? (
              <div className="min-w-0">
                <div className="mb-3 -ml-2 flex min-h-8 flex-wrap items-center gap-2">
                  <EditableTitle
                    key={selectedEnvironment.id}
                    name={selectedEnvironment.name}
                    label="Environment name"
                    editing={
                      renaming?.at === "title" &&
                      renaming.environmentId === selectedEnvironment.id
                    }
                    onStartEdit={() =>
                      startRename(selectedEnvironment.id, "title")
                    }
                    onFinishEdit={(name) =>
                      void finishRename(selectedEnvironment.id, name)
                    }
                  />
                  {newVariableButton}
                  <DropdownMenu>
                    <DropdownMenuTrigger asChild>
                      <Button
                        variant="outline"
                        size="icon-sm"
                        className="text-muted-foreground"
                        aria-label="More environment actions"
                        data-environment-actions=""
                        title="More environment actions"
                      >
                        <Ellipsis className="size-4" />
                      </Button>
                    </DropdownMenuTrigger>
                    <DropdownMenuContent
                      align="end"
                      className="min-w-60"
                      onCloseAutoFocus={(event) => event.preventDefault()}
                    >
                      {linked ? (
                        privateFile ? (
                          <DropdownMenuItem
                            onSelect={() =>
                              setDialog({
                                kind: "share",
                                source: selectedEnvironment,
                              })
                            }
                          >
                            <Globe />
                            Make public…
                          </DropdownMenuItem>
                        ) : (
                          <DropdownMenuItem
                            disabled={moving}
                            onSelect={() => void makePrivate()}
                          >
                            <Lock />
                            Make private…
                          </DropdownMenuItem>
                        )
                      ) : null}
                      <DropdownMenuItem
                        onSelect={() => void duplicateSelectedEnvironment()}
                      >
                        <Copy />
                        Duplicate environment
                        <DropdownMenuShortcut>⌘⇧D</DropdownMenuShortcut>
                      </DropdownMenuItem>
                      <DropdownMenuSeparator />
                      <DropdownMenuItem
                        variant="destructive"
                        onSelect={() =>
                          void deleteEnvironment(selectedEnvironment.id)
                        }
                      >
                        <Trash2 />
                        Delete environment
                      </DropdownMenuItem>
                    </DropdownMenuContent>
                  </DropdownMenu>
                </div>
                {table}
              </div>
            ) : null}
          </div>
        ) : (
          <div className="border-t px-4 py-12 text-center text-sm">
            <div className="font-medium wrap-anywhere">
              {selectedCollectionName ?? "This collection"} has no environments
              yet.
            </div>
            <div className="mt-4 flex flex-wrap justify-center gap-2">
              <Button
                onClick={(event) => {
                  event.currentTarget.focus();
                  void createEnvironment();
                }}
              >
                <Plus className="size-4" />
                New environment
                <Kbd>⌘⇧N</Kbd>
              </Button>
              <Button
                variant="outline"
                onClick={() => environmentInputRef.current?.click()}
              >
                <Upload className="size-4" />
                Import
                <Kbd>⌘I</Kbd>
              </Button>
            </div>
          </div>
        )
      ) : null}
      {scope === "collection" && collections.length ? (
        <div
          className={cn(
            "grid gap-4",
            collections.length > 1 &&
              "grid-cols-1 min-[52rem]:grid-cols-[184px_minmax(0,1fr)]",
          )}
        >
          {collections.length > 1 ? (
            <ListDrawer
              title="Collections"
              items={collections.map((collection) => ({
                id: collection.id,
                name: collection.name,
                icon: collection.repository && <RepositoryIcon />,
                markTitle:
                  collection.id === activeCollectionId
                    ? "Open in the sidebar"
                    : undefined,
              }))}
              selectedId={selectedCollectionId}
              onSelect={setPickedCollectionId}
            />
          ) : null}
          <div className="min-w-0">
            <div className="mb-3 -ml-2 flex min-h-8 flex-wrap items-center gap-2">
              {/* Collections are renamed on the Collections page. */}
              <EditableTitle
                name={selectedCollectionName ?? ""}
                label="Collection name"
              />
              {newVariableButton}
            </div>
            {table}
          </div>
        </div>
      ) : null}
    </div>
  );
}

// The row whose key or value field has focus.
function focusedVariableIndex() {
  const index = document.activeElement?.getAttribute("data-variable-index");
  return index ? Number(index) : undefined;
}

function Kbd({ children }: { children: ReactNode }) {
  return <kbd className="app-mono mx-0.5 text-xs opacity-80">{children}</kbd>;
}
