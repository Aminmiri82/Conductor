import { Globe, Lock, Pencil, Trash2, Undo2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import type { VariableEntry, VariableTarget } from "@/features/types";

export type PublicEdit = {
  target: VariableTarget;
  key: string;
} & (
  | { kind: "edit" }
  | { kind: "makePublic"; value: string }
  | { kind: "makePrivate"; value: string }
);

export function VariableActions({
  variable,
  target,
  privateEnvironment,
  onEdit,
  onRemove,
  disabled,
}: {
  variable: VariableEntry;
  target: VariableTarget;
  privateEnvironment: boolean;
  onEdit: (edit: PublicEdit) => void;
  onRemove?: () => void;
  disabled?: boolean;
}) {
  const { key, origin, value, presentation } = variable;
  const missing = origin === "missingSecret" && !value;
  const reset = presentation?.removal === "useShared";
  const actions = [];
  if (
    !privateEnvironment &&
    !missing &&
    (origin === "local" || origin === "missingSecret")
  ) {
    actions.push({
      title: "Make public",
      icon: Globe,
      run: () => onEdit({ kind: "makePublic", target, key, value }),
    });
  }
  if (origin === "shared" && presentation?.editShared) {
    actions.push({
      title: "Make private",
      icon: Lock,
      run: () => onEdit({ kind: "makePrivate", target, key, value }),
    });
  }
  if (presentation?.editShared) {
    actions.push({
      title: "Edit public value",
      icon: Pencil,
      run: () => onEdit({ kind: "edit", target, key }),
    });
  }
  if (onRemove && !missing && presentation?.removal !== "none") {
    actions.push({
      title: reset
        ? "Use public value"
        : presentation
          ? "Remove private value"
          : "Remove variable",
      icon: reset ? Undo2 : Trash2,
      run: onRemove,
    });
  }
  return actions.map(({ title, icon: Icon, run }) => (
    <Button
      key={title}
      variant="ghost"
      size="icon"
      className={
        Icon === Trash2
          ? "size-6 text-muted-foreground hover:bg-destructive/10 hover:text-destructive"
          : "size-6 text-muted-foreground hover:text-foreground"
      }
      title={title}
      aria-label={key ? `${title} for ${key}` : title}
      disabled={disabled}
      onClick={(event) => {
        event.currentTarget.focus();
        run();
      }}
    >
      <Icon className="size-4" />
    </Button>
  ));
}
