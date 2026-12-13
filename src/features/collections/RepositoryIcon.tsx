import { GitBranch } from "lucide-react";

export function RepositoryIcon() {
  return (
    <GitBranch
      className="size-3.5 shrink-0 text-[var(--app-dim)]"
      aria-label="Repository collection"
    />
  );
}
