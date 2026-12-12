import type { ComponentProps, ReactNode } from "react";
import { Plus, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { cn } from "@/lib/utils";

// The pieces the editable-row tables share (headers, params, form data,
// variables). Columns differ per table, so each table passes its own
// `grid-cols-[...]` class to `HeaderRow` and `Row`; it must be a literal in
// that table's file for Tailwind to see it.

export function TableFrame({
  className,
  children,
}: {
  className?: string;
  children: ReactNode;
}) {
  return (
    <div
      className={cn(
        "overflow-x-auto rounded-lg border bg-background app-scroll",
        className,
      )}
    >
      {children}
    </div>
  );
}

export function HeaderRow({
  columns,
  className,
  children,
}: {
  columns: string;
  className?: string;
  children: ReactNode;
}) {
  return (
    <div
      className={cn(
        "grid h-8 items-center border-b bg-muted/50 px-1 text-xs font-medium text-muted-foreground",
        columns,
        className,
      )}
    >
      {children}
    </div>
  );
}

export function Row({
  columns,
  className,
  children,
}: {
  columns: string;
  className?: string;
  children: ReactNode;
}) {
  return (
    <div
      className={cn(
        "grid items-center border-b px-1 last:border-b-0 has-[>input[type=checkbox]:not(:checked)]:text-muted-foreground hover:bg-foreground/3 focus-within:bg-foreground/4",
        columns,
        className,
      )}
    >
      {children}
    </div>
  );
}

export function CheckboxCell({
  label,
  checked,
  onChange,
}: {
  label?: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <input
      type="checkbox"
      aria-label={label}
      className="mx-auto size-3.5 accent-primary focus-visible:outline-offset-2"
      checked={checked}
      onChange={(event) => onChange(event.target.checked)}
    />
  );
}

export function CellInput({ className, ...props }: ComponentProps<"input">) {
  return (
    <Input
      className={cn(
        "app-mono h-8 rounded-none border-0 bg-transparent text-xs shadow-none focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-ring/70 dark:bg-transparent",
        className,
      )}
      {...props}
    />
  );
}

export function RemoveButton({
  className,
  title,
  onClick,
}: {
  className?: string;
  title?: string;
  onClick: () => void;
}) {
  return (
    <Button
      variant="ghost"
      size="icon"
      className={cn(
        "size-7 justify-self-center text-muted-foreground hover:text-destructive dark:hover:bg-destructive/10",
        className,
      )}
      onClick={onClick}
      title={title ?? "Remove row"}
      aria-label={title ?? "Remove row"}
    >
      <Trash2 className="size-3.5" />
    </Button>
  );
}

export function AddRowButton({
  onClick,
  children,
}: {
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <div className="p-1">
      <Button
        variant="ghost"
        size="sm"
        className="h-7 gap-1.5 text-xs text-[var(--app-dim)]"
        onClick={onClick}
      >
        <Plus className="size-3.5" />
        {children}
      </Button>
    </div>
  );
}
