import { useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  Check,
  CheckCircle2,
  ChevronDown,
  Save,
  SendHorizontal,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type {
  RequestDetail,
  ResolvedRequestPreview,
  UrlDisplayMode,
} from "@/features/types";
import { parseVariableTokens } from "@/features/variables/variableTokens";
import { useWorkspaceUiStore } from "@/features/workspace/workspaceUiStore";

// `null` is a secret, whose value Rust does not send. A name that is not a
// key has no value from the last resolve (it was typed since).
type VariableValues = Partial<ResolvedRequestPreview["variableValues"]>;

const methods = [
  "GET",
  "POST",
  "PUT",
  "PATCH",
  "DELETE",
  "QUERY",
  "HEAD",
  "OPTIONS",
];

export function RequestUrlBar({
  request,
  sending,
  saving,
  saveBlocked,
  executionBlocked,
  dirty,
  unresolvedKeys,
  variableValues,
  onChange,
  onSend,
  onSave,
  onCopyCurl,
}: {
  request: Pick<RequestDetail, "name" | "method" | "url">;
  sending: boolean;
  saving: boolean;
  saveBlocked: boolean;
  executionBlocked: boolean;
  dirty: boolean;
  unresolvedKeys: string[];
  variableValues: VariableValues;
  onChange: (patch: Partial<RequestDetail>) => void;
  onSend: () => void;
  onSave: () => void;
  onCopyCurl: (includeValues: boolean) => Promise<boolean>;
}) {
  const urlMode = useWorkspaceUiStore(
    (state) => state.workspaceUi.urlDisplayMode,
  );

  return (
    <div className="grid min-w-0 grid-cols-[96px_minmax(0,1fr)_auto_auto] items-center gap-y-1 @min-[620px]:grid-cols-[minmax(116px,20%)_96px_minmax(0,1fr)_auto_auto]">
      <Input
        aria-label="Request name"
        className="col-span-full -ml-2.5 truncate border-transparent bg-transparent text-sm font-medium hover:border-input dark:bg-transparent @min-[620px]:col-span-1 @min-[620px]:mr-2"
        placeholder="Request name"
        value={request.name}
        onChange={(event) => onChange({ name: event.target.value })}
      />
      <Select
        value={request.method}
        onValueChange={(method) => onChange({ method })}
      >
        <SelectTrigger
          aria-label="Request method"
          className="method-field app-mono w-full rounded-r-none text-xs font-semibold [&_svg]:text-current"
          data-method={request.method}
        >
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {methods.map((method) => (
            <SelectItem key={method} value={method}>
              {method}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      <VariableUrlInput
        value={request.url}
        mode={urlMode}
        unresolvedKeys={unresolvedKeys}
        variableValues={variableValues}
        onChange={(url) => onChange({ url })}
      />
      <Button
        variant="ghost"
        size="icon"
        className={`ml-2 ${
          dirty ? "bg-accent text-primary" : "text-muted-foreground"
        }`}
        aria-label="Save request"
        onClick={onSave}
        title={saving ? "Saving request" : dirty ? "Unsaved changes" : "Saved"}
        disabled={saving || saveBlocked}
      >
        <Save className={`size-4 ${saving ? "opacity-60" : ""}`} />
      </Button>
      <div className="ml-2 flex">
        <Button
          className="w-22 rounded-r-none px-2 text-sm font-semibold hover:bg-primary/90"
          onClick={onSend}
          disabled={sending || executionBlocked}
          title="Send request (⌘↵)"
        >
          {!sending && <SendHorizontal className="size-4" />}
          {sending ? "Sending" : "Send"}
        </Button>
        <SendMenu onCopyCurl={onCopyCurl} executionBlocked={executionBlocked} />
      </div>
    </div>
  );
}

function SendMenu({
  onCopyCurl,
  executionBlocked,
}: {
  onCopyCurl: (includeValues: boolean) => Promise<boolean>;
  executionBlocked: boolean;
}) {
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 1500);
    return () => clearTimeout(timer);
  }, [copied]);

  const copy = (includeValues: boolean) => {
    if (executionBlocked && includeValues) return;
    void onCopyCurl(includeValues).then(setCopied);
  };

  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          className="w-7 rounded-l-none border-l-primary-foreground/25 px-0 hover:bg-primary/90 aria-expanded:bg-primary/90"
          title={copied ? "Copied" : "More ways to use this request"}
          aria-label={copied ? "Copied" : "More ways to use this request"}
        >
          {copied ? (
            <Check className="size-3.5" />
          ) : (
            <ChevronDown className="size-3.5" />
          )}
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-72">
        <DropdownMenuItem
          className="flex-col items-start gap-0"
          onSelect={() => copy(false)}
        >
          Copy as cURL
          <span className="text-xs text-[var(--app-dim)]">
            Variables stay as {"<name>"} placeholders
          </span>
        </DropdownMenuItem>
        <DropdownMenuItem
          className="flex-col items-start gap-0"
          disabled={executionBlocked}
          onSelect={() => copy(true)}
        >
          Copy as cURL with values
          <span className="text-xs text-[var(--app-dim)]">
            Variables filled in, secrets included
          </span>
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function VariableUrlInput({
  value,
  mode,
  unresolvedKeys,
  variableValues,
  onChange,
}: {
  value: string;
  mode: UrlDisplayMode;
  unresolvedKeys: string[];
  variableValues: VariableValues;
  onChange: (value: string) => void;
}) {
  const inputRef = useRef<HTMLInputElement>(null);
  const [editing, setEditing] = useState(mode === "flat");
  const tokens = useMemo(() => parseVariableTokens(value), [value]);
  const unresolved = useMemo(() => new Set(unresolvedKeys), [unresolvedKeys]);

  useEffect(() => {
    if (mode === "flat") setEditing(true);
    else setEditing(false);
  }, [mode]);

  useEffect(() => {
    if (editing) inputRef.current?.focus();
  }, [editing]);

  if (editing || mode === "flat") {
    return (
      <Input
        ref={inputRef}
        data-url-input
        aria-label="Request URL"
        placeholder="Enter a URL"
        className="app-mono relative rounded-l-none border-l-0 bg-muted text-xs dark:bg-muted"
        value={value}
        spellCheck={false}
        onBlur={() => {
          if (mode !== "flat") setEditing(false);
        }}
        onChange={(event) => onChange(event.target.value)}
      />
    );
  }

  return (
    <button
      data-url-input
      aria-label="Request URL"
      className="app-mono relative flex h-8 min-w-0 items-center rounded-r-lg border border-l-0 border-input bg-muted px-2.5 text-left text-xs outline-none hover:border-foreground/20 focus-visible:ring-2 focus-visible:ring-ring/50"
      onClick={() => setEditing(true)}
      type="button"
    >
      <span className="min-w-0 flex-1 truncate">
        {!value && <span className="text-muted-foreground">Enter a URL</span>}
        {tokens.map((token, index) =>
          token.kind === "text" ? (
            <span key={index} className="text-[var(--app-text)]">
              {token.value}
            </span>
          ) : (
            <VariableToken
              key={index}
              mode={mode}
              name={token.name}
              unresolved={unresolved.has(token.name)}
              resolvedValue={valueOf(variableValues, token.name)}
            />
          ),
        )}
      </span>
    </button>
  );
}

function VariableToken({
  name,
  mode,
  unresolved,
  resolvedValue,
}: {
  name: string;
  mode: UrlDisplayMode;
  unresolved: boolean;
  resolvedValue?: string | null;
}) {
  if (mode === "hybrid") {
    return (
      <span className="group mx-0.5 inline-grid align-middle">
        <span className="col-start-1 row-start-1 self-center group-hover:invisible">
          <span className="text-[var(--app-dim)]">{"{{"}</span>
          <span
            className={
              unresolved ? "text-amber-300" : "text-[var(--app-accent)]"
            }
          >
            {name}
          </span>
          <span className="text-[var(--app-dim)]">{"}}"}</span>
        </span>
        <span className="invisible col-start-1 row-start-1 inline-flex group-hover:visible">
          <VariableChip
            name={name}
            unresolved={unresolved}
            resolvedValue={resolvedValue}
          />
        </span>
      </span>
    );
  }

  if (mode === "syntax") {
    return (
      <span className="group/var">
        <span className="text-[var(--app-dim)]">{"{{"}</span>
        <span
          className={unresolved ? "text-amber-300" : "text-[var(--app-accent)]"}
        >
          {name}
        </span>
        <span className="text-[var(--app-dim)]">{"}}"}</span>
        <VariableTooltip
          name={name}
          unresolved={unresolved}
          resolvedValue={resolvedValue}
        />
      </span>
    );
  }

  return (
    <VariableChip
      name={name}
      unresolved={unresolved}
      resolvedValue={resolvedValue}
    />
  );
}

function VariableChip({
  name,
  unresolved,
  resolvedValue,
}: {
  name: string;
  unresolved: boolean;
  resolvedValue?: string | null;
}) {
  return (
    <span
      className="group/var mx-0.5 inline-flex items-center gap-1 border px-1.5 py-0.5 font-medium"
      style={{
        borderRadius: "var(--app-radius)",
        borderColor: unresolved
          ? "rgb(252 211 77 / 0.45)"
          : "color-mix(in oklab, var(--app-accent) 38%, transparent)",
        background: unresolved
          ? "rgb(252 211 77 / 0.1)"
          : "color-mix(in oklab, var(--app-accent) 14%, transparent)",
        color: unresolved ? "#fcd34d" : "var(--app-accent)",
      }}
    >
      {unresolved ? (
        <AlertTriangle className="size-3" />
      ) : (
        <CheckCircle2 className="size-3" />
      )}
      {name}
      <VariableTooltip
        name={name}
        unresolved={unresolved}
        resolvedValue={resolvedValue}
      />
    </span>
  );
}

function VariableTooltip({
  name,
  unresolved,
  resolvedValue,
}: {
  name: string;
  unresolved: boolean;
  resolvedValue?: string | null;
}) {
  return (
    <span className="pointer-events-none absolute top-full left-0 z-50 mt-1 hidden w-max max-h-40 max-w-full overflow-hidden rounded-md border bg-popover px-2 py-1 text-xs font-normal whitespace-normal wrap-anywhere text-popover-foreground shadow-lg group-hover/var:block">
      <span className="text-[var(--app-dim)]">{name}</span>
      <span className="px-1 text-[var(--app-dim)]">=</span>
      <span>{unresolved ? "undefined" : describeValue(resolvedValue)}</span>
    </span>
  );
}

function describeValue(value: string | null | undefined) {
  if (value === undefined) return "resolved value unavailable";
  if (value === null) return "secret";
  return value === "" ? "(empty)" : value;
}

// A plain object also answers for names like `toString`, so only a string or
// null counts as a value.
function valueOf(values: VariableValues, name: string) {
  const value = values[name];
  return typeof value === "string" || value === null ? value : undefined;
}
