import { save } from "@tauri-apps/plugin-dialog";
import { AlertTriangle, Download } from "lucide-react";
import { lazy, Suspense, useMemo, useState } from "react";
import { Button } from "@/components/ui/button";
import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
} from "@/components/ui/resizable";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { RequestUrlBar } from "@/features/requests/RequestUrlBar";
import { KeyValueTable } from "@/features/requests/KeyValueTable";
import { BodyEditor } from "@/features/requests/BodyEditor";
import { AuthEditor } from "@/features/requests/AuthEditor";
import { RequestTabsBar } from "@/features/requests/RequestTabsBar";
import { useVariableMasks } from "@/features/variables/variableMasks";
import {
  useWorkspaceStore,
  useUnavailableEnvironment,
} from "@/features/workspace/workspaceStore";
import { useDraftStore, useDraftValue } from "@/features/workspace/draftStore";
import { useResponseStore } from "@/features/workspace/responseStore";
import { useWorkspaceUiStore } from "@/features/workspace/workspaceUiStore";
import { api } from "@/lib/tauri";
import { usePageHiddenFor } from "@/lib/usePageHiddenFor";
import type {
  KeyValue,
  RequestBody,
  ResolvedRequestPreview,
  SendRequestResult,
} from "@/features/types";

const ResponseViewer = lazy(() =>
  import("@/features/requests/ResponseViewer").then((module) => ({
    default: module.ResponseViewer,
  })),
);

const VariablesSection = lazy(
  () => import("@/features/variables/VariableEditor"),
);
const RepositoryConflict = lazy(() => import("./RepositoryConflict"));

// Split into sections that each select only the draft fields they render,
// so a keystroke in one field does not re-render the rest of the workspace.
export function RequestWorkspace() {
  const activeRequestId = useWorkspaceStore((state) => state.activeRequestId);
  const [focus, setFocus] = useState<{ id: string; key: string }>();
  const hasDraft = useDraftStore((state) =>
    activeRequestId ? state.drafts.has(activeRequestId) : false,
  );
  const conflict = useWorkspaceStore(
    (state) =>
      state.tabs.find((tab) => tab.requestId === activeRequestId)?.conflict,
  );

  if (!activeRequestId || !hasDraft) return <EmptyWorkspace />;

  return (
    <section className="flex h-full min-h-0 flex-col bg-[var(--app-bg)]">
      <RequestTabsBar />
      <UrlBarSection
        requestId={activeRequestId}
        onSetup={(key) => setFocus({ id: activeRequestId, key })}
      />
      {conflict ? (
        <Suspense>
          <RepositoryConflict
            key={JSON.stringify([activeRequestId, conflict.revision])}
            requestId={activeRequestId}
            revision={conflict.revision}
          />
        </Suspense>
      ) : null}
      <ResizablePanelGroup orientation="vertical" className="min-h-0 flex-1">
        <ResizablePanel defaultSize="58%" minSize="34%">
          <RequestEditors
            requestId={activeRequestId}
            focusKey={focus?.id === activeRequestId ? focus.key : undefined}
            onFocused={() => setFocus(undefined)}
          />
        </ResizablePanel>
        <ResizableHandle className="bg-[var(--app-line)]" />
        <ResizablePanel defaultSize="42%" minSize="24%">
          <ResponsePane requestId={activeRequestId} />
        </ResizablePanel>
      </ResizablePanelGroup>
    </section>
  );
}

function EmptyWorkspace() {
  const hasCollection = useWorkspaceStore((state) =>
    Boolean(state.activeCollectionId),
  );
  const hasItems = useWorkspaceStore((state) => state.tree.length > 0);
  return (
    <section className="grid h-full place-items-center bg-background p-6">
      <div className="max-w-xs text-center">
        <h2 className="text-sm font-semibold">
          {hasCollection ? "No request selected" : "Open a collection"}
        </h2>
        <p className="mt-1 text-sm leading-5 text-muted-foreground">
          {!hasCollection
            ? "Use the sidebar to create a collection, import from Postman, or open a repository."
            : hasItems
              ? "Choose a request in the sidebar or search this collection."
              : "Create a request to get started."}
        </p>
        {hasCollection && (
          <Button
            variant="outline"
            className="mt-4 gap-3"
            onClick={() => {
              if (hasItems)
                window.dispatchEvent(new Event("conductor:open-request"));
              else
                void useWorkspaceStore.getState().createRequestNextToActive();
            }}
          >
            {hasItems ? "Open request" : "New request"}
            <kbd className="text-xs text-muted-foreground">
              {hasItems ? "⌘O" : "⌘N"}
            </kbd>
          </Button>
        )}
      </div>
    </section>
  );
}

const NO_UNRESOLVED: string[] = [];
const NO_VALUES: ResolvedRequestPreview["variableValues"] = {};

function UrlBarSection({
  requestId,
  onSetup,
}: {
  requestId: string;
  onSetup: (key: string) => void;
}) {
  const name = useDraftValue(requestId, (request) => request.name);
  const method = useDraftValue(requestId, (request) => request.method);
  const url = useDraftValue(requestId, (request) => request.url);
  const updateRequest = useWorkspaceStore((state) => state.updateRequest);
  const sendActiveRequest = useWorkspaceStore(
    (state) => state.sendActiveRequest,
  );
  const saveActiveRequest = useWorkspaceStore(
    (state) => state.saveActiveRequest,
  );
  const sending = useWorkspaceStore((state) =>
    state.sendingRequestIds.has(requestId),
  );
  const copyActiveRequestAsCurl = useWorkspaceStore(
    (state) => state.copyActiveRequestAsCurl,
  );
  const saving = useWorkspaceStore((state) => state.saving);
  const repositoryRequest = useDraftValue(requestId, (request) =>
    Boolean(request.repositoryRevision),
  );
  const tab = useWorkspaceStore((state) =>
    state.tabs.find((tab) => tab.requestId === requestId),
  );
  const unresolved =
    useDraftStore(
      (state) => state.previews.get(requestId)?.unresolvedVariables,
    ) ?? NO_UNRESOLVED;
  const rawValues =
    useDraftStore((state) => state.previews.get(requestId)?.variableValues) ??
    NO_VALUES;

  const targets = useDraftStore(
    (state) => state.previews.get(requestId)?.variableTargets,
  );
  const masks = useVariableMasks();
  const variableValues = useMemo(
    () =>
      targets
        ? Object.fromEntries(
            Object.entries(rawValues).map(([key, value]) => {
              const target = targets[key];
              return [
                key,
                target && masks.isMasked(target, key, value === null)
                  ? null
                  : value,
              ];
            }),
          )
        : rawValues,
    [targets, rawValues, masks],
  );
  const collectionId = useDraftValue(
    requestId,
    (request) => request.collectionId,
  );
  const unavailable = useUnavailableEnvironment(collectionId);
  if (name === undefined || method === undefined || url === undefined) {
    return null;
  }

  return (
    <div className="@container relative z-10 shrink-0 px-4 pt-2 pb-1">
      <RequestUrlBar
        request={{ name, method, url }}
        sending={sending}
        saving={saving}
        saveBlocked={Boolean(tab?.conflict)}
        executionBlocked={unavailable || tab?.conflict?.revision === null}
        dirty={tab?.dirty ?? false}
        unresolvedKeys={unresolved}
        variableValues={variableValues}
        onChange={updateRequest}
        onSend={() => void sendActiveRequest()}
        onSave={() => void saveActiveRequest()}
        onCopyCurl={copyActiveRequestAsCurl}
      />
      {unavailable ? (
        <p role="alert" className="mt-2 text-xs text-amber-300">
          Your environment is unavailable. Choose another or select No
          environment to continue.
        </p>
      ) : repositoryRequest && !tab?.conflict && !unresolved.length ? (
        <div className="mt-2 text-xs text-[var(--app-dim)]">
          Request changes are public in this repository. Use variables for
          private values.
        </div>
      ) : null}
      {unresolved.length ? (
        <div className="mt-2 flex items-start gap-2 rounded-md border border-amber-400/20 bg-amber-400/10 px-3 py-2 text-xs text-amber-200">
          <AlertTriangle className="mt-0.5 size-3.5 shrink-0" />
          <div className="min-w-0 flex-1 wrap-anywhere">
            <span className="font-medium">Unresolved variables: </span>
            {unresolved.map((key) => `{{${key}}}`).join(", ")}
          </div>
          <button
            type="button"
            className="shrink-0 underline underline-offset-2"
            onClick={() => {
              useWorkspaceUiStore
                .getState()
                .setRequestEditorTab(requestId, "variables");
              onSetup(unresolved[0]);
            }}
          >
            Set up values
          </button>
        </div>
      ) : null}
    </div>
  );
}

// Radix tabs mount only the active panel, so only that editor subscribes.
function RequestEditors({
  requestId,
  focusKey,
  onFocused,
}: {
  requestId: string;
  focusKey?: string;
  onFocused: () => void;
}) {
  const activeEditorTab = useWorkspaceUiStore(
    (state) => state.workspaceUi.requestEditorTabs[requestId] ?? "params",
  );
  const setRequestEditorTab = useWorkspaceUiStore(
    (state) => state.setRequestEditorTab,
  );

  return (
    <Tabs
      value={activeEditorTab}
      onValueChange={(value) =>
        setRequestEditorTab(requestId, value as typeof activeEditorTab)
      }
      className="flex h-full min-h-0 flex-col gap-0"
    >
      <div className="flex shrink-0 border-b px-4">
        <TabsList variant="line" aria-label="Request editor" className="p-0">
          <TabsTrigger value="params">Params</TabsTrigger>
          <TabsTrigger value="headers">Headers</TabsTrigger>
          <TabsTrigger value="auth">Auth</TabsTrigger>
          <TabsTrigger value="body">Body</TabsTrigger>
          <TabsTrigger value="variables">Variables</TabsTrigger>
        </TabsList>
      </div>
      <TabsContent value="params" className="min-h-0 flex-1 p-0">
        <ParamsEditor requestId={requestId} />
      </TabsContent>
      <TabsContent value="headers" className="min-h-0 flex-1 p-0">
        <HeadersEditor requestId={requestId} />
      </TabsContent>
      <TabsContent value="auth" className="min-h-0 flex-1 p-0">
        <AuthSection requestId={requestId} />
      </TabsContent>
      <TabsContent value="body" className="min-h-0 flex-1 p-0">
        <BodySection requestId={requestId} />
      </TabsContent>
      <TabsContent value="variables" className="min-h-0 flex-1 p-0">
        <Suspense>
          <VariablesSection
            requestId={requestId}
            focusKey={focusKey}
            onFocused={onFocused}
          />
        </Suspense>
      </TabsContent>
    </Tabs>
  );
}

function ParamsEditor({ requestId }: { requestId: string }) {
  const pathParams = useDraftValue(requestId, (request) => request.pathParams);
  const query = useDraftValue(requestId, (request) => request.query);
  const updateRequest = useWorkspaceStore((state) => state.updateRequest);
  if (!pathParams || !query) return null;

  return (
    <ScrollArea className="h-full">
      <div className="flex flex-col gap-2 px-4 py-2">
        <ParameterSection
          title="Path parameters"
          rows={pathParams}
          onChange={(pathParams) => updateRequest({ pathParams })}
          placeholder="Path parameter"
          empty={
            <>
              Add <code className="app-mono text-foreground">:name</code> to the
              URL path to define a parameter.
            </>
          }
        />
        <ParameterSection
          title="Query parameters"
          rows={query}
          onChange={(query) => updateRequest({ query })}
          placeholder="Query parameter"
          empty={
            <>
              Add <code className="app-mono text-foreground">?name=value</code>{" "}
              to the URL to define a parameter.
            </>
          }
        />
      </div>
    </ScrollArea>
  );
}

function HeadersEditor({ requestId }: { requestId: string }) {
  const headers = useDraftValue(requestId, (request) => request.headers);
  const updateRequest = useWorkspaceStore((state) => state.updateRequest);
  if (!headers) return null;

  return (
    <ScrollArea className="h-full">
      <div className="p-4">
        <KeyValueTable
          rows={headers}
          onChange={(headers) => updateRequest({ headers })}
          placeholder="Header"
        />
      </div>
    </ScrollArea>
  );
}

function AuthSection({ requestId }: { requestId: string }) {
  const auth = useDraftValue(requestId, (request) => request.auth);
  const inheritedAuth = useDraftStore(
    (state) => state.previews.get(requestId)?.inheritedAuth,
  );
  const updateRequest = useWorkspaceStore((state) => state.updateRequest);

  return (
    <ScrollArea className="h-full">
      <div className="p-4">
        <AuthEditor
          auth={auth ?? null}
          inheritedAuth={inheritedAuth}
          onChange={(auth) => updateRequest({ auth })}
        />
      </div>
    </ScrollArea>
  );
}

function BodySection({ requestId }: { requestId: string }) {
  const body = useDraftValue(requestId, (request) => request.body);
  const updateRequest = useWorkspaceStore((state) => state.updateRequest);

  return (
    <BodyEditor
      key={requestId}
      body={body ?? emptyBody()}
      onChange={(body) => updateRequest({ body })}
    />
  );
}

// How long the app stays in the background before the response viewer lets
// go of its document. Coming back reads the body from Rust again.
const RELEASE_RESPONSE_AFTER_MS = 60_000;

function ResponsePane({ requestId }: { requestId: string }) {
  const response = useResponseStore((state) => state.responses.get(requestId));
  const sending = useWorkspaceStore((state) =>
    state.sendingRequestIds.has(requestId),
  );
  const released = usePageHiddenFor(RELEASE_RESPONSE_AFTER_MS);

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex min-h-9 shrink-0 items-center gap-3 border-b bg-card px-4 py-1">
        <h3 className="text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">
          Response
        </h3>
        {response ? (
          <>
            <div className="app-mono flex min-w-0 flex-1 flex-wrap items-center gap-x-3 gap-y-1 text-xs tabular-nums text-muted-foreground">
              <span className={statusClass(response.statusCode)}>
                {response.statusCode}
              </span>
              <span>{response.durationMs} ms</span>
              <span>{formatBytes(response.bodyBytes)}</span>
              {response.updatedVariables.length ? (
                <span className="text-emerald-300">
                  {response.updatedVariables.length} variable
                  {response.updatedVariables.length === 1 ? "" : "s"} saved
                </span>
              ) : null}
              {response.variableWarnings.length ? (
                <span className="text-amber-300">
                  {response.variableWarnings.length} variable warning
                  {response.variableWarnings.length === 1 ? "" : "s"}
                </span>
              ) : null}
            </div>
            <Button
              variant="ghost"
              size="sm"
              className="-mr-2 gap-1.5 text-xs text-muted-foreground"
              onClick={() => void downloadBody(response)}
            >
              <Download className="size-4" />
              Download
            </Button>
          </>
        ) : null}
      </div>
      <div className="min-h-0 flex-1">
        {response?.bodyFormat === "binary" ? (
          // Never the text viewer: it would read the file's bytes as text.
          sending ? (
            <ResponsePlaceholder sending />
          ) : (
            <BinaryResponse response={response} />
          )
        ) : response && !released ? (
          <Suspense fallback={<ResponsePlaceholder sending={sending} />}>
            <ResponseViewer sending={sending} historyId={response.historyId} />
          </Suspense>
        ) : (
          <ResponsePlaceholder sending={sending} />
        )}
      </div>
    </div>
  );
}

function statusClass(code: number) {
  if (code >= 500) return "font-semibold text-red-300";
  if (code >= 400) return "font-semibold text-amber-300";
  if (code >= 300) return "font-semibold text-sky-300";
  return "font-semibold text-emerald-300";
}

function ResponsePlaceholder({ sending }: { sending: boolean }) {
  return (
    <div
      role="status"
      className="grid h-full place-items-center px-4 text-xs leading-5 text-muted-foreground"
    >
      {sending ? "Sending request" : "Send a request to see the response."}
    </div>
  );
}

function BinaryResponse({ response }: { response: SendRequestResult }) {
  return (
    <div className="app-scroll h-full overflow-auto p-4 text-xs leading-5 wrap-anywhere text-muted-foreground">
      Binary response
      {response.bodyContentType ? ` (${response.bodyContentType})` : ""}. Use
      Download to save{" "}
      <span className="app-mono text-foreground">
        {response.downloadFileName}
      </span>
      .
    </div>
  );
}

function formatBytes(bytes: number) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function ParameterSection({
  title,
  rows,
  onChange,
  placeholder,
  empty,
}: {
  title: string;
  rows: KeyValue[];
  onChange: (rows: KeyValue[]) => void;
  placeholder: string;
  empty: React.ReactNode;
}) {
  if (!rows.length) {
    return (
      <p className="order-last text-xs leading-5 text-muted-foreground">
        {empty}
      </p>
    );
  }
  return (
    <section>
      <h3 className="mb-1.5 text-xs font-semibold">{title}</h3>
      <KeyValueTable
        rows={rows}
        onChange={onChange}
        placeholder={placeholder}
      />
    </section>
  );
}

function emptyBody() {
  return {
    mode: "none",
    raw: "",
    rawLanguage: "json",
    formData: [],
    urlencoded: [],
    graphql: { query: "", variables: "" },
    file: { path: null, contentType: null },
  } satisfies RequestBody;
}

// Saves only the response body, which Rust has.
async function downloadBody(response: SendRequestResult) {
  const path = await save({ defaultPath: response.downloadFileName });
  if (!path) return;
  try {
    await api.saveResponseBody(response.historyId, path);
  } catch (error) {
    useWorkspaceStore.getState().setError(error);
  }
}
