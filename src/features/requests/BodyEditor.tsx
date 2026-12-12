import { lazy, Suspense } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { FileUp, X } from "lucide-react";
import {
  AddRowButton,
  CellInput,
  CheckboxCell,
  HeaderRow,
  RemoveButton,
  Row,
  TableFrame,
} from "@/components/EditableTable";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Textarea } from "@/components/ui/textarea";
import { Input } from "@/components/ui/input";
import type {
  BodyField,
  BodyFieldType,
  BodyMode,
  RequestBody,
} from "@/features/types";
import { KeyValueTable } from "@/features/requests/KeyValueTable";
import { pickOption } from "@/lib/options";

// CodeMirror stays out of the main chunk.
const RawBodyEditor = lazy(() =>
  import("@/features/requests/RawBodyEditor").then((module) => ({
    default: module.RawBodyEditor,
  })),
);

const bodyModes = [
  ["none", "No body"],
  ["raw", "Raw"],
  ["formdata", "Form data"],
  ["urlencoded", "URL encoded"],
  ["graphql", "GraphQL"],
  ["file", "Binary file"],
] as const satisfies readonly (readonly [BodyMode, string])[];

const fieldTypes = [
  ["text", "Text"],
  ["file", "File"],
] as const satisfies readonly (readonly [BodyFieldType, string])[];

const formDataColumns =
  "grid-cols-[34px_minmax(84px,0.7fr)_80px_minmax(140px,1.3fr)_34px]";

export function BodyEditor({
  body,
  onChange,
}: {
  body: RequestBody;
  onChange: (body: RequestBody) => void;
}) {
  return (
    <div className="@container flex h-full min-h-0 flex-col">
      <div className="flex shrink-0 items-center gap-2 border-b px-4 py-2">
        <Select
          value={body.mode}
          onValueChange={(value) => {
            const mode = pickOption(bodyModes, value);
            if (mode) onChange({ ...body, mode });
          }}
        >
          <SelectTrigger aria-label="Body type" className="w-44">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {bodyModes.map(([id, label]) => (
              <SelectItem key={id} value={id}>
                {label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        {body.mode === "raw" ? (
          <Select
            value={body.rawLanguage ?? "json"}
            onValueChange={(rawLanguage) => onChange({ ...body, rawLanguage })}
          >
            <SelectTrigger aria-label="Body format" className="w-32">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="json">JSON</SelectItem>
              <SelectItem value="text">Text</SelectItem>
              <SelectItem value="xml">XML</SelectItem>
            </SelectContent>
          </Select>
        ) : null}
      </div>
      {body.mode === "raw" ? (
        <Suspense fallback={<div className="min-h-0 flex-1" />}>
          <RawBodyEditor
            initial={body.raw ?? ""}
            onChange={(raw) => onChange({ ...body, raw })}
          />
        </Suspense>
      ) : (
        <ScrollArea className="min-h-0 flex-1">
          {body.mode === "formdata" ? (
            <div className="p-4">
              <FormDataEditor
                rows={body.formData ?? []}
                onChange={(formData) => onChange({ ...body, formData })}
              />
            </div>
          ) : null}
          {body.mode === "urlencoded" ? (
            <div className="p-4">
              <KeyValueTable
                rows={body.urlencoded ?? []}
                onChange={(urlencoded) => onChange({ ...body, urlencoded })}
                placeholder="Field"
              />
            </div>
          ) : null}
          {body.mode === "graphql" ? (
            <GraphqlEditor
              query={body.graphql?.query ?? ""}
              variables={body.graphql?.variables ?? ""}
              onChange={(graphql) => onChange({ ...body, graphql })}
            />
          ) : null}
          {body.mode === "file" ? (
            <BinaryFileEditor
              path={body.file?.path ?? null}
              contentType={body.file?.contentType ?? ""}
              onChange={(file) => onChange({ ...body, file })}
            />
          ) : null}
          {body.mode === "none" ? (
            <div className="p-8 text-center text-xs text-muted-foreground">
              This request does not send a body.
            </div>
          ) : null}
        </ScrollArea>
      )}
    </div>
  );
}

function GraphqlEditor({
  query,
  variables,
  onChange,
}: {
  query: string;
  variables: string;
  onChange: (graphql: { query: string; variables: string }) => void;
}) {
  return (
    <div className="grid divide-y @min-[560px]:grid-cols-[minmax(0,1.25fr)_minmax(220px,0.75fr)] @min-[560px]:divide-x @min-[560px]:divide-y-0">
      <div className="min-w-0">
        <div className="border-b px-4 py-2 text-xs font-medium text-muted-foreground">
          Query
        </div>
        <Textarea
          className="min-h-32 @min-[560px]:min-h-[380px] resize-none rounded-none border-0 bg-transparent px-4 py-3 app-mono text-xs leading-5 shadow-none focus-visible:ring-inset dark:bg-transparent"
          aria-label="GraphQL query"
          value={query}
          spellCheck={false}
          onChange={(event) =>
            onChange({ query: event.target.value, variables })
          }
        />
      </div>
      <div className="min-w-0">
        <div className="border-b px-4 py-2 text-xs font-medium text-muted-foreground">
          Variables
        </div>
        <Textarea
          className="min-h-32 @min-[560px]:min-h-[380px] resize-none rounded-none border-0 bg-transparent px-4 py-3 app-mono text-xs leading-5 shadow-none focus-visible:ring-inset dark:bg-transparent"
          aria-label="GraphQL variables"
          value={variables}
          placeholder="{}"
          spellCheck={false}
          onChange={(event) =>
            onChange({ query, variables: event.target.value })
          }
        />
      </div>
    </div>
  );
}

function BinaryFileEditor({
  path,
  contentType,
  onChange,
}: {
  path: string | null;
  contentType: string;
  onChange: (file: { path: string | null; contentType: string | null }) => void;
}) {
  async function chooseFile() {
    const selected = await open({ multiple: false });
    if (typeof selected === "string") {
      onChange({ path: selected, contentType });
    }
  }

  return (
    <div className="space-y-3 p-4">
      <Input
        aria-label="Content-Type"
        className="app-mono max-w-sm text-xs"
        value={contentType}
        placeholder="Content-Type"
        onChange={(event) =>
          onChange({ path, contentType: event.target.value || null })
        }
      />
      <div className="overflow-hidden rounded-lg border">
        <div className="grid h-8 grid-cols-[120px_minmax(0,1fr)_34px] items-center border-b bg-muted/50 px-2 text-xs font-medium text-muted-foreground">
          <div>File</div>
          <div className="px-2">Path</div>
          <div />
        </div>
        <div className="grid grid-cols-[120px_minmax(0,1fr)_34px] items-center px-2">
          <Button
            variant="ghost"
            className="h-8 justify-start gap-2 px-1 text-xs text-muted-foreground"
            onClick={() => void chooseFile()}
          >
            <FileUp className="size-3.5 shrink-0" />
            Choose
          </Button>
          <div
            className="app-mono truncate px-2 text-xs text-muted-foreground"
            title={path ?? undefined}
          >
            {path || "No file selected"}
          </div>
          <Button
            variant="ghost"
            size="icon"
            className="size-7 text-muted-foreground"
            aria-label="Remove file"
            disabled={!path}
            onClick={() => onChange({ path: null, contentType })}
          >
            <X className="size-3.5" />
          </Button>
        </div>
      </div>
    </div>
  );
}

function FormDataEditor({
  rows,
  onChange,
}: {
  rows: BodyField[];
  onChange: (rows: BodyField[]) => void;
}) {
  function update(index: number, patch: Partial<BodyField>) {
    onChange(rows.map((row, i) => (i === index ? { ...row, ...patch } : row)));
  }

  async function chooseFile(index: number) {
    const selected = await open({ multiple: false });
    if (typeof selected === "string") {
      update(index, { filePath: selected });
    }
  }

  return (
    <TableFrame>
      <HeaderRow columns={formDataColumns}>
        <div />
        <div className="px-2.5">Key</div>
        <div className="px-2.5">Type</div>
        <div className="px-2.5">Value</div>
        <div />
      </HeaderRow>
      {rows.map((row, index) => (
        <Row key={index} columns={formDataColumns}>
          <CheckboxCell
            label="Enable field"
            checked={row.enabled ?? true}
            onChange={(enabled) => update(index, { enabled })}
          />
          <CellInput
            aria-label="Field key"
            value={row.key}
            onChange={(event) => update(index, { key: event.target.value })}
          />
          <Select
            value={row.fieldType ?? "text"}
            onValueChange={(value) => {
              const fieldType = pickOption(fieldTypes, value);
              if (!fieldType) return;
              update(index, {
                fieldType,
                value: fieldType === "file" ? "" : row.value,
                filePath: null,
                contentType: null,
              });
            }}
          >
            <SelectTrigger
              size="sm"
              aria-label="Field type"
              className="w-full border-transparent text-xs dark:bg-transparent"
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {fieldTypes.map(([id, label]) => (
                <SelectItem key={id} value={id}>
                  {label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          {row.fieldType === "file" ? (
            <div className="flex min-w-0 flex-wrap items-center gap-x-1">
              <Button
                variant="ghost"
                className="app-mono h-8 min-w-0 flex-[1_1_100px] justify-start truncate px-2 text-xs text-muted-foreground"
                onClick={() => void chooseFile(index)}
              >
                <FileUp className="size-4 shrink-0" />
                <span className="truncate">
                  {row.filePath || "Choose file"}
                </span>
              </Button>
              <CellInput
                className="min-w-0 flex-[1_1_112px]"
                value={row.contentType ?? ""}
                placeholder="Content-Type"
                onChange={(event) =>
                  update(index, { contentType: event.target.value || null })
                }
              />
            </div>
          ) : (
            <CellInput
              aria-label="Field value"
              value={row.value}
              onChange={(event) => update(index, { value: event.target.value })}
            />
          )}
          <RemoveButton
            title="Remove field"
            onClick={() => onChange(rows.filter((_, i) => i !== index))}
          />
        </Row>
      ))}
      <AddRowButton
        onClick={() =>
          onChange([
            ...rows,
            {
              key: "",
              value: "",
              enabled: true,
              fieldType: "text",
              filePath: null,
              contentType: null,
            },
          ])
        }
      >
        Add field
      </AddRowButton>
    </TableFrame>
  );
}
