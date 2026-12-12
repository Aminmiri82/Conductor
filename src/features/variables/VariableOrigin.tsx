import type { VariableEntry } from "@/features/types";

export function VariableOrigin({ variable }: { variable: VariableEntry }) {
  const { origin, presentation } = variable;
  if (!origin) return null;
  if (origin === "missingSecret") {
    return (
      <span className="text-[11px] text-amber-400">Missing private value</span>
    );
  }
  return (
    <span className="text-[11px] text-[var(--app-dim)]">
      {origin === "shared"
        ? "Public"
        : presentation?.removal === "useShared"
          ? "Private override"
          : "Private"}
    </span>
  );
}
