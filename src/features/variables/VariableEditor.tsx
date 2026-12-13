import {
  lazy,
  memo,
  Suspense,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { VariableActions, type PublicEdit } from "./VariableActions";
import {
  CellInput,
  CheckboxCell,
  HeaderRow,
  TableFrame,
  Row,
} from "@/components/EditableTable";
import { openSettings } from "@/features/shell/openSettings";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { api } from "@/lib/tauri";
import { pickOption } from "@/lib/options";
import { variableNames } from "@/features/variables/variableTokens";
import { useSaveVariables } from "@/features/variables/useSaveVariables";
import { VariableOrigin } from "@/features/variables/VariableOrigin";
import {
  applyRequestVariableChanges,
  requestVariableChanges,
  overlayVariableEdits,
  requestVariableRows,
  type ScopedVariables,
  type RemovedVariable,
  type RequestVariableRow,
} from "@/features/variables/variableChanges";
import { MaskButton } from "./MaskButton";
import { useVariableMasks } from "./variableMasks";
import { SaveState } from "./SaveState";
import {
  createAutosaver,
  flushVariableEdits,
  trackVariableAutosave,
  VARIABLE_AUTOSAVE,
} from "./autosave";
import type {
  EnvironmentSummary,
  KeyValue,
  VariableScope,
  VariableTarget,
} from "@/features/types";
import { useDraftStore, useDraftValue } from "@/features/workspace/draftStore";
import {
  useActiveEnvironment,
  useWorkspaceStore,
} from "@/features/workspace/workspaceStore";

const SharedVariableDialog = lazy(() =>
  import("./SharedVariableDialog").then(({ SharedVariableDialog }) => ({
    default: SharedVariableDialog,
  })),
);

type FocusRequest = { focusKey?: string; onFocused?: () => void };
export default function VariablesSection({
  requestId,
  focusKey,
  onFocused,
}: { requestId: string } & FocusRequest) {
  const collectionId = useDraftValue(
    requestId,
    (request) => request.collectionId,
  );
  const linked = useDraftValue(requestId, (request) =>
    Boolean(request.repositoryRevision),
  );
  const variableNames = useRequestVariableNames(requestId);
  const activeEnvironment = useActiveEnvironment(collectionId);
  return collectionId !== undefined ? (
    <VariableEditor
      key={JSON.stringify([requestId, activeEnvironment?.id])}
      focusKey={focusKey}
      onFocused={onFocused}
      activeEnvironment={activeEnvironment}
      collectionId={collectionId}
      variableNames={variableNames}
      linked={Boolean(linked)}
    />
  ) : null;
}

const scopeOptions = [
  ["environment", "Environment"],
  ["collection", "Collection"],
  ["global", "Global"],
] as const satisfies readonly (readonly [VariableScope, string])[];

type Session = {
  names: string[];
  stored: ScopedVariables;
  edits: ReadonlyMap<string, RequestVariableRow>;
  removed: readonly RemovedVariable[];
};

function loadScopedVariables(
  collectionId: string,
  environmentId: string | undefined,
  names: string[],
): Promise<ScopedVariables> {
  return names.length
    ? api.requestVariables(collectionId, environmentId ?? null, names)
    : Promise.resolve({ global: [], collection: [], environment: [] });
}

// Memoized so typing in the URL re-renders this table only when the set of
// referenced names actually changes.
const VariableEditor = memo(function VariableEditor({
  collectionId,
  variableNames,
  linked,
  activeEnvironment,
  focusKey,
  onFocused,
}: FocusRequest & {
  activeEnvironment?: EnvironmentSummary;
  collectionId: string;
  variableNames: string[];
  linked: boolean;
}) {
  const { status, setStatus, save: saveVariables } = useSaveVariables();
  const { isMasked, setMasked } = useVariableMasks();
  const [sharedEdit, setSharedEdit] = useState<PublicEdit>();
  const collectionVersion = useWorkspaceStore((state) =>
    state.repositoryCollectionVersions.get(collectionId),
  );
  const environmentId = activeEnvironment?.id;
  const [shown, setShown] = useState<Session>();
  const [loadError, setLoadError] = useState<string>();
  const [reloadVersion, setReloadVersion] = useState(0);
  const retryAfterSave = useRef(false);
  const retryLoad = () => setReloadVersion((n) => n + 1);
  const session = useRef<Session | undefined>(undefined);

  function commit(next: Session) {
    session.current = next;
    setShown(next);
  }

  function targetFor(scope: VariableScope): VariableTarget | null {
    if (scope === "global") return { scope };
    if (scope === "collection") return { scope, collectionId };
    return environmentId ? { scope, environmentId } : null;
  }

  // This table is keyed by request and environment. Save the original row
  // even when a refresh changes scope precedence or the request drops a key.
  async function persist() {
    const submitted = session.current;
    if (!submitted || (!submitted.edits.size && !submitted.removed.length))
      return true;
    const edited = [...submitted.edits.values()];
    const changes = requestVariableChanges({
      edited,
      removed: submitted.removed,
      targetFor,
    });
    if (linked) {
      for (const change of changes) {
        const scope = change.target.scope;
        if (scope === "global") continue;
        const keys = new Set(
          edited
            .filter((row) => row.originalScope === scope && row.scope === scope)
            .map((row) => row.key),
        );
        change.baseline = submitted.stored[scope].filter((row) =>
          keys.has(row.key),
        );
      }
    }
    const result = await saveVariables(changes);
    if (!result) return false;
    let stored = applyRequestVariableChanges(
      submitted.stored,
      edited,
      submitted.removed,
    );
    if (result.needsReload) {
      try {
        stored = await loadScopedVariables(
          collectionId,
          environmentId,
          submitted.names,
        );
      } catch (error) {
        setLoadError(String(error));
      }
    }
    const latest = session.current ?? submitted;
    const edits = new Map(latest.edits);
    for (const [key, row] of submitted.edits) {
      const next = edits.get(key);
      if (next === row) edits.delete(key);
      else if (next) edits.set(key, { ...next, originalScope: row.scope });
    }
    commit({
      names: submitted.names,
      stored,
      edits,
      removed: latest.removed.filter((row) => !submitted.removed.includes(row)),
    });
    if (retryAfterSave.current) {
      retryAfterSave.current = false;
      retryLoad();
    }
    return true;
  }

  const [autosaver] = useState(() =>
    createAutosaver(persist, VARIABLE_AUTOSAVE),
  );
  useEffect(() => trackVariableAutosave(autosaver), [autosaver]);

  useEffect(() => {
    let generation = 0;
    let timer: number | undefined;
    async function reload(current: number) {
      const saved = await flushVariableEdits();
      if (current !== generation) return;
      if (!saved) {
        retryAfterSave.current = true;
        setLoadError("Save or correct pending variable edits first.");
        return;
      }
      retryAfterSave.current = false;
      const before = session.current;
      const stored = await loadScopedVariables(
        collectionId,
        environmentId,
        variableNames,
      );
      if (current !== generation) return;
      if (session.current !== before) {
        timer = window.setTimeout(load, VARIABLE_AUTOSAVE.delayMs);
        return;
      }
      setLoadError(undefined);
      commit({ names: variableNames, stored, edits: new Map(), removed: [] });
    }
    function load() {
      window.clearTimeout(timer);
      const current = ++generation;
      void reload(current).catch((error) => {
        if (current !== generation) return;
        setLoadError(String(error));
      });
    }
    if (session.current && session.current.names !== variableNames)
      timer = window.setTimeout(load, 150);
    else load();
    window.addEventListener("conductor:variables-closed", load);
    return () => {
      generation++;
      window.clearTimeout(timer);
      window.removeEventListener("conductor:variables-closed", load);
    };
  }, [
    collectionId,
    collectionVersion,
    environmentId,
    variableNames,
    reloadVersion,
  ]);

  const stored = shown?.stored;
  const removed = shown?.removed;
  const names = shown?.names;
  const baseRows = useMemo(
    () =>
      stored && removed && names
        ? requestVariableRows(
            names,
            applyRequestVariableChanges(stored, [], removed),
            Boolean(environmentId),
          )
        : [],
    [names, stored, removed, environmentId],
  );
  const rows = useMemo(() => {
    if (!shown) return [];
    const visible = overlayVariableEdits(baseRows, shown.edits);
    // Keep the table stable while typing. On failure retain only current
    // references and unsaved rows that the user can still correct.
    if (!loadError || shown.names === variableNames) return visible;
    const current = new Set(variableNames);
    return visible.filter(
      (row) => current.has(row.key) || shown.edits.has(row.key),
    );
  }, [shown, baseRows, loadError, variableNames]);

  const focusInput = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (!focusKey || !focusInput.current) return;
    focusInput.current.focus();
    onFocused?.();
  }, [focusKey, onFocused, rows]);

  function updateRow(
    row: RequestVariableRow,
    patch: Partial<RequestVariableRow>,
    immediate = true,
  ) {
    const current = session.current;
    if (!current) return;
    const edits = new Map(current.edits);
    edits.set(row.key, { ...row, ...patch });
    commit({ ...current, edits });
    setStatus("idle");
    if (immediate) void autosaver.flush();
    else autosaver.schedule();
  }

  function removeRow(row: RequestVariableRow) {
    const current = session.current;
    if (!current) return;
    const edits = new Map(current.edits);
    edits.delete(row.key);
    commit({
      ...current,
      edits,
      removed: [...current.removed, { scope: row.scope, key: row.key }],
    });
    void autosaver.flush();
  }

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex shrink-0 flex-wrap items-center gap-2 border-b px-4 py-1.5 text-xs">
        <div className="flex min-w-0 flex-[1_1_10rem] items-center gap-1 text-muted-foreground">
          <span
            className="truncate font-medium text-foreground"
            title={activeEnvironment?.name}
          >
            {activeEnvironment?.name ?? "No environment"}
          </span>
          <span className="shrink-0">
            · {linked ? "Edits save privately" : "Autosave on"}
          </span>
        </div>
        <SaveState status={status} onRetry={() => void autosaver.flush()} />
        <Button
          variant="ghost"
          className="h-7 px-2 text-xs"
          onClick={async (event) => {
            event.currentTarget.focus();
            if (!(await autosaver.flush())) return;
            openSettings({
              tab: "variables",
              target: environmentId
                ? { scope: "environment", environmentId }
                : { scope: "collection", collectionId },
            });
          }}
        >
          Manage variables
        </Button>
      </div>
      <ScrollArea className="min-h-0 flex-1">
        <div className="p-4">
          <TableFrame className="grid grid-cols-[28px_minmax(80px,.8fr)_116px_minmax(120px,1.5fr)_36px_auto]">
            <HeaderRow columns="grid-cols-subgrid" className="col-span-full">
              <div>
                <span className="sr-only">Enabled</span>
              </div>
              <div className="px-2">Key</div>
              <div className="px-1">Scope</div>
              <div className="px-2">Value</div>
              <div>Mask</div>
              <div />
            </HeaderRow>
            {loadError && (
              <p
                role="alert"
                className="col-span-full p-3 text-xs text-destructive"
              >
                {loadError}{" "}
                <button type="button" className="underline" onClick={retryLoad}>
                  Retry loading
                </button>
              </p>
            )}
            {loadError && !rows.length ? null : !shown ||
              (shown.names !== variableNames && !rows.length) ? (
              <p
                role="status"
                className="col-span-full p-3 text-xs text-muted-foreground"
              >
                Loading variables…
              </p>
            ) : rows.length ? (
              rows.map((row) => {
                const target = targetFor(row.scope);
                if (!target) return null;
                const masked = isMasked(target, row.key, row.sensitive);
                return (
                  <Row
                    key={row.key}
                    columns="grid-cols-subgrid"
                    className="col-span-full"
                  >
                    {row.origin === "missingSecret" && !row.value ? (
                      <div />
                    ) : (
                      <CheckboxCell
                        label={`Enable ${row.key}`}
                        checked={row.enabled}
                        onChange={(enabled) => updateRow(row, { enabled })}
                      />
                    )}
                    <div className="min-w-0 px-2">
                      <div
                        title={row.key}
                        className="app-mono truncate text-xs text-[var(--app-text)]"
                      >
                        {row.key}
                      </div>
                      <VariableOrigin variable={row} />
                    </div>
                    <Select
                      value={row.scope}
                      disabled={
                        row.presentation?.fixedKey || status === "saving"
                      }
                      onValueChange={(value) => {
                        const scope = pickOption(scopeOptions, value);
                        if (scope) updateRow(row, { scope });
                      }}
                    >
                      <SelectTrigger
                        aria-label={`Scope for ${row.key}`}
                        className="h-8 w-full min-w-0 gap-0.5 rounded-none border-0 bg-transparent px-1 text-xs shadow-none focus-visible:ring-inset dark:bg-transparent"
                      >
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        {scopeOptions
                          .filter(
                            ([id]) => id !== "environment" || environmentId,
                          )
                          .map(([id, label]) => (
                            <SelectItem key={id} value={id}>
                              {label}
                            </SelectItem>
                          ))}
                      </SelectContent>
                    </Select>
                    <CellInput
                      className="truncate px-2 focus:text-clip"
                      value={row.value}
                      aria-label={`Value for ${row.key}`}
                      type={masked ? "password" : "text"}
                      ref={row.key === focusKey ? focusInput : undefined}
                      data-variable-value={row.key}
                      onBlur={() => void autosaver.flush()}
                      placeholder={
                        row.origin === "missingSecret"
                          ? "Enter private value"
                          : undefined
                      }
                      onChange={(event) =>
                        updateRow(
                          row,
                          {
                            value: event.target.value,
                            enabled:
                              row.origin === "missingSecret" || row.enabled,
                          },
                          false,
                        )
                      }
                    />
                    <MaskButton
                      name={row.key}
                      masked={masked}
                      onChange={(masked) => setMasked(target, row.key, masked)}
                    />
                    <div className="flex items-center justify-end gap-0.5 pr-1">
                      <VariableActions
                        variable={row}
                        target={target}
                        privateEnvironment={
                          row.scope === "environment" &&
                          Boolean(activeEnvironment?.privateFile)
                        }
                        onEdit={setSharedEdit}
                        onRemove={
                          row.originalScope || shown?.edits.has(row.key)
                            ? () => removeRow(row)
                            : undefined
                        }
                        disabled={status === "saving"}
                      />
                    </div>
                  </Row>
                );
              })
            ) : (
              <div className="col-span-full px-3 py-8 text-center text-xs text-[var(--app-dim)]">
                No {"{{variables}}"} found in this request.
              </div>
            )}
          </TableFrame>
        </div>
      </ScrollArea>
      {sharedEdit ? (
        <Suspense>
          <SharedVariableDialog
            edit={sharedEdit}
            prepare={autosaver.flush}
            onClose={() => setSharedEdit(undefined)}
          />
        </Suspense>
      ) : null}
    </div>
  );
});

// The variable names a request references, sorted. Each part is scanned only
// when it changes, so a URL keystroke never rescans a large raw body, and the
// same array comes back while the set of names is unchanged.
function useRequestVariableNames(requestId: string): string[] {
  const name = useDraftValue(requestId, (request) => request.name);
  const url = useDraftValue(requestId, (request) => request.url);
  const headers = useDraftValue(requestId, (request) => request.headers);
  const query = useDraftValue(requestId, (request) => request.query);
  const pathParams = useDraftValue(requestId, (request) => request.pathParams);
  const ownAuth = useDraftValue(requestId, (request) => request.auth);
  const inheritedAuth = useDraftStore(
    (state) => state.previews.get(requestId)?.inheritedAuth,
  );
  const auth = ownAuth ?? inheritedAuth;
  const body = useDraftValue(requestId, (request) => request.body);
  const preRequestScript = useDraftValue(
    requestId,
    (request) => request.preRequestScript,
  );
  const testScript = useDraftValue(requestId, (request) => request.testScript);

  const lineNames = useMemo(
    () =>
      collectNames((collect) => {
        collect(name);
        collect(url);
        collectKeyValues(headers ?? [], collect);
        collectKeyValues(query ?? [], collect);
        collectKeyValues(pathParams ?? [], collect);
        collect(auth?.token);
        collect(auth?.username);
        collect(auth?.password);
        collect(auth?.key);
        collect(auth?.value);
      }),
    [name, url, headers, query, pathParams, auth],
  );
  const bodyNames = useMemo(
    () =>
      collectNames((collect) => {
        if (!body) return;
        collect(body.raw);
        collectKeyValues(body.formData ?? [], collect);
        for (const field of body.formData ?? []) {
          collect(field.filePath);
          collect(field.contentType);
        }
        collectKeyValues(body.urlencoded ?? [], collect);
        collect(body.graphql?.query);
        collect(body.graphql?.variables);
        collect(body.file?.path);
        collect(body.file?.contentType);
      }),
    [body],
  );
  const scriptNames = useMemo(
    () =>
      collectNames((collect) => {
        collect(JSON.stringify(preRequestScript ?? null));
        collect(JSON.stringify(testScript ?? null));
      }),
    [preRequestScript, testScript],
  );

  // Joined into one string so an unchanged set keeps the same array.
  const joined = useMemo(
    () =>
      [...new Set([...lineNames, ...bodyNames, ...scriptNames])]
        .sort((a, b) => a.localeCompare(b))
        .join("\0"),
    [lineNames, bodyNames, scriptNames],
  );
  return useMemo(() => (joined ? joined.split("\0") : []), [joined]);
}

function collectNames(
  scan: (collect: (value?: string | null) => void) => void,
): Set<string> {
  const names = new Set<string>();
  scan((value) => {
    if (!value) return;
    // `{{}}` has no name to edit; Rust lists it as unresolved.
    for (const name of variableNames(value)) {
      if (name) names.add(name);
    }
  });
  return names;
}

function collectKeyValues(
  rows: KeyValue[],
  collect: (value?: string | null) => void,
) {
  for (const row of rows) {
    collect(row.key);
    collect(row.value);
  }
}
