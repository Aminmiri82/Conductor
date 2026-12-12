import { Fragment, type KeyboardEvent, type ReactNode, useRef } from "react";
import { Plus } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from "@/components/ui/context-menu";
import { cn } from "@/lib/utils";

export function SectionTitle({ title, sub }: { title: string; sub?: string }) {
  return (
    <div className="mb-4">
      <h2 className="text-base font-semibold text-foreground">{title}</h2>
      {sub ? (
        <div className="mt-1 text-xs leading-5 text-muted-foreground">
          {sub}
        </div>
      ) : null}
    </div>
  );
}

export function SettingRow({
  label,
  hint,
  children,
}: {
  label: string;
  hint: string;
  children: ReactNode;
}) {
  return (
    <div className="flex flex-wrap items-center justify-between gap-3 border-t py-4">
      <div>
        <div className="text-sm font-medium text-foreground">{label}</div>
        <div className="mt-0.5 text-xs text-[var(--app-dim)]">{hint}</div>
      </div>
      {children}
    </div>
  );
}

export function navigateOptions(event: KeyboardEvent<HTMLElement>) {
  if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  const vertical = event.currentTarget.tagName === "NAV";
  const current = event.target;
  if (!(current instanceof HTMLButtonElement)) return;
  const { firstElementChild, lastElementChild } = event.currentTarget;
  let next;
  switch (event.key) {
    case "Home":
      next = firstElementChild;
      break;
    case "End":
      next = lastElementChild;
      break;
    case vertical ? "ArrowUp" : "ArrowLeft":
      next = current.previousElementSibling ?? lastElementChild;
      break;
    case vertical ? "ArrowDown" : "ArrowRight":
      next = current.nextElementSibling ?? firstElementChild;
      break;
    default:
      return;
  }
  if (next instanceof HTMLButtonElement) {
    event.preventDefault();
    next.focus();
    next.click();
  }
}

export function Segmented<T extends string>({
  value,
  options,
  onChange,
}: {
  value: T;
  options: readonly (readonly [T, string])[];
  onChange: (value: T) => void;
}) {
  return (
    <div
      onKeyDown={navigateOptions}
      className="inline-flex max-w-full flex-wrap gap-0.5 border bg-muted p-0.5 text-xs"
      style={{
        borderColor: "var(--app-line)",
        borderRadius: "var(--app-radius)",
      }}
    >
      {options.map(([id, label]) => (
        <button
          key={id}
          className={cn(
            "h-6 px-2.5 font-medium",
            value === id
              ? "bg-primary text-primary-foreground"
              : "text-muted-foreground hover:text-foreground",
          )}
          style={{ borderRadius: "max(0px, calc(var(--app-radius) - 2px))" }}
          tabIndex={value === id ? 0 : -1}
          aria-pressed={value === id}
          onClick={() => onChange(id)}
        >
          {label}
        </button>
      ))}
    </div>
  );
}

export const drawerAction =
  "size-6 text-[var(--app-dim)] hover:text-[var(--app-text)]";

type ListDrawerItem = {
  id: string;
  name: string;
  // A dot before the name, e.g. the collection open in the sidebar.
  markTitle?: string;
  badge?: ReactNode;
  aside?: ReactNode;
};

// A right-click action on a drawer row. It runs once the menu has closed, so
// focus can move (to a name field, a prompt) without the menu taking it back.
type ListDrawerAction = {
  label: string;
  icon: ReactNode;
  destructive?: boolean;
  run: (id: string) => void;
};

// The list beside a settings page's detail: pick one item, or add one.
export function ListDrawer({
  title,
  items,
  selectedId,
  onSelect,
  createTitle,
  onCreate,
  actions,
  itemActions,
  editingId,
  editLabel,
  onFinishEdit,
}: {
  title: string;
  items: ListDrawerItem[];
  selectedId: string | undefined;
  onSelect: (id: string) => void;
  createTitle?: string;
  onCreate?: () => void;
  // More header buttons, placed before the create button.
  actions?: ReactNode;
  itemActions?: ListDrawerAction[];
  // The row whose name is being edited in place.
  editingId?: string;
  editLabel?: string;
  // `null` cancels the edit.
  onFinishEdit?: (id: string, name: string | null) => void;
}) {
  const pending = useRef<(() => void) | null>(null);
  // Escape unmounts the name field, and the blur that follows must not save.
  const cancelled = useRef(false);
  return (
    <div className="self-start overflow-hidden rounded-lg border bg-card">
      <div className="flex h-8 items-center justify-between border-b border-[var(--app-line)] bg-muted pr-1 pl-3">
        <span className="text-xs font-medium text-muted-foreground">
          {title}
        </span>
        <span className="flex items-center">
          {actions}
          {onCreate ? (
            <Button
              variant="ghost"
              size="icon"
              className={drawerAction}
              title={createTitle}
              aria-label={createTitle}
              onClick={(event) => {
                event.currentTarget.focus();
                onCreate();
              }}
            >
              <Plus className="size-4" />
            </Button>
          ) : null}
        </span>
      </div>
      {items.map((item) => {
        const selected = item.id === selectedId;
        const rowClass = cn(
          "flex h-8 w-full items-center gap-2 border-l-2 border-transparent px-2.5 text-left text-sm focus-visible:-outline-offset-2",
          selected
            ? "border-primary bg-accent text-foreground"
            : "text-muted-foreground hover:bg-muted hover:text-foreground",
        );
        const mark = item.markTitle ? (
          <span
            className="size-1.5 shrink-0 rounded-full bg-primary"
            title={item.markTitle}
          />
        ) : null;
        if (item.id === editingId) {
          return (
            <div key={item.id} className={rowClass}>
              {mark}
              <input
                autoFocus
                defaultValue={item.name}
                aria-label={editLabel}
                className="-mx-1 h-6 min-w-0 flex-1 border border-[var(--app-accent)] bg-[var(--app-panel-2)] px-1 text-xs text-[var(--app-text)] outline-none"
                style={{ borderRadius: "var(--app-radius)" }}
                onFocus={(event) => {
                  cancelled.current = false;
                  event.currentTarget.select();
                }}
                onKeyDown={(event) => {
                  if (event.key === "Enter") event.currentTarget.blur();
                  if (event.key === "Escape") {
                    cancelled.current = true;
                    onFinishEdit?.(item.id, null);
                  }
                }}
                onBlur={(event) => {
                  if (!cancelled.current) {
                    onFinishEdit?.(item.id, event.currentTarget.value);
                  }
                }}
                data-cancel-on-escape
              />
            </div>
          );
        }
        const row = (
          <button
            key={item.id}
            className={rowClass}
            title={item.name}
            aria-current={selected ? "true" : undefined}
            onClick={() => onSelect(item.id)}
          >
            {mark}
            <span className="min-w-0 flex-1 truncate">{item.name}</span>
            {item.badge}
            {item.aside !== undefined ? (
              <span className="app-mono text-xs text-muted-foreground">
                {item.aside}
              </span>
            ) : null}
          </button>
        );
        if (!itemActions?.length) return row;
        return (
          <ContextMenu key={item.id}>
            <ContextMenuTrigger asChild>{row}</ContextMenuTrigger>
            <ContextMenuContent
              className="w-48"
              onCloseAutoFocus={(event) => {
                event.preventDefault();
                const run = pending.current;
                pending.current = null;
                run?.();
              }}
            >
              {itemActions.map((action) => (
                <Fragment key={action.label}>
                  {action.destructive ? <ContextMenuSeparator /> : null}
                  <ContextMenuItem
                    variant={action.destructive ? "destructive" : "default"}
                    onSelect={() => {
                      pending.current = () => action.run(item.id);
                    }}
                  >
                    {action.icon}
                    {action.label}
                  </ContextMenuItem>
                </Fragment>
              ))}
            </ContextMenuContent>
          </ContextMenu>
        );
      })}
    </div>
  );
}

const titleClass =
  "h-8 min-w-24 flex-1 truncate border border-transparent px-2 text-left text-sm leading-[30px] font-semibold text-foreground";

// A detail page's heading. With `onStartEdit` the name is the rename control:
// click it to edit. Place it in a `-ml-2` row so the text lines up.
export function EditableTitle({
  name,
  label,
  editing = false,
  onStartEdit,
  onFinishEdit,
}: {
  name: string;
  label: string;
  editing?: boolean;
  onStartEdit?: () => void;
  // `null` cancels the edit.
  onFinishEdit?: (name: string | null) => void;
}) {
  // Escape unmounts the field, and the blur that follows must not save.
  const cancelled = useRef(false);
  if (editing) {
    return (
      <input
        autoFocus
        defaultValue={name}
        aria-label={label}
        className={cn(titleClass, "border-primary bg-muted outline-none")}
        style={{ borderRadius: "var(--app-radius)" }}
        onFocus={(event) => {
          cancelled.current = false;
          event.currentTarget.select();
        }}
        onKeyDown={(event) => {
          if (event.key === "Enter") event.currentTarget.blur();
          if (event.key === "Escape") {
            cancelled.current = true;
            onFinishEdit?.(null);
          }
        }}
        onBlur={(event) => {
          if (!cancelled.current) onFinishEdit?.(event.currentTarget.value);
        }}
        data-cancel-on-escape
      />
    );
  }
  if (!onStartEdit)
    return (
      <div className={titleClass} title={name}>
        {name}
      </div>
    );
  return (
    <button
      className={cn(
        titleClass,
        "cursor-text hover:border-[var(--app-line)] hover:bg-[var(--app-panel-2)]",
      )}
      style={{ borderRadius: "var(--app-radius)" }}
      title={`${name} · Click to rename`}
      onClick={onStartEdit}
    >
      {name}
    </button>
  );
}
