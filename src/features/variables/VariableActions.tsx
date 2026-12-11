import { Pencil, Share2, Trash2, Undo2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import type { VariableEntry, VariableTarget } from "@/features/types";

export type PublicEdit = {
  target: VariableTarget;
  key?: string;
  localValue?: string;
};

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
      icon: Share2,
      run: () => onEdit({ target, key, localValue: value }),
    });
  }
  if (presentation?.editShared) {
    actions.push({
      title: "Edit public value",
      icon: Pencil,
      run: () => onEdit({ target, key }),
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
      className="size-6 shrink-0 text-[var(--app-dim)]"
      title={title}
      aria-label={key ? `${title} for ${key}` : title}
      disabled={disabled}
      onClick={run}
    >
      <Icon className="size-3.5" />
    </Button>
  ));
}
