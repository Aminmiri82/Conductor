import { useMemo, useState } from "react";
import {
  Command,
  CommandDialog,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
} from "@/components/ui/command";
import {
  flattenRequests,
  searchRequests,
} from "@/features/requests/requestSearch";
import { useWorkspaceStore } from "@/features/workspace/workspaceStore";

// Rendering every request of a large collection on each keystroke is what made
// this dialog slow; nobody scrolls past the first screenful of results.
const RESULT_LIMIT = 50;

export function OpenRequestDialog({
  open,
  onOpenChange,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const tree = useWorkspaceStore((state) => state.tree);
  const selectRequest = useWorkspaceStore((state) => state.selectRequest);
  const requests = useMemo(() => flattenRequests(tree), [tree]);
  const [search, setSearch] = useState("");
  const { results, total } = useMemo(
    () => searchRequests(requests, search, RESULT_LIMIT),
    [requests, search],
  );

  return (
    <CommandDialog
      open={open}
      onOpenChange={(open) => {
        if (!open) setSearch("");
        onOpenChange(open);
      }}
      title="Open request"
      description="Search requests in the active collection."
      className="border border-[var(--app-line)] bg-[var(--app-panel)] text-[var(--app-text)] sm:max-w-2xl"
    >
      <Command className="bg-[var(--app-panel)]" shouldFilter={false}>
        <CommandInput
          placeholder="Search by name, method, or folder…"
          value={search}
          onValueChange={setSearch}
        />
        <CommandList className="app-scroll max-h-[min(420px,50vh)]">
          <CommandEmpty>No requests found.</CommandEmpty>
          <CommandGroup heading="Requests">
            {results.map((request) => (
              <CommandItem
                key={request.id}
                className="h-8 py-1"
                value={request.id}
                onSelect={() => {
                  setSearch("");
                  onOpenChange(false);
                  void selectRequest(request.id);
                }}
              >
                <span
                  className="method-label app-mono w-14 shrink-0 px-0.5 leading-5 text-left text-[11px] font-semibold"
                  data-method={request.method}
                >
                  {request.method}
                </span>
                <span className="min-w-0 flex-1 truncate text-sm">
                  {request.name}
                </span>
                <span className="min-w-0 max-w-[45%] truncate text-xs text-muted-foreground">
                  {request.parentPath}
                </span>
              </CommandItem>
            ))}
          </CommandGroup>
          {total > results.length ? (
            <div className="px-3 py-2 text-xs text-[var(--app-dim)]">
              Showing {results.length} of {total}. Keep typing to narrow.
            </div>
          ) : null}
        </CommandList>
      </Command>
    </CommandDialog>
  );
}
