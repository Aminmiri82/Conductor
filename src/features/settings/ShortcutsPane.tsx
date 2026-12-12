import { SectionTitle } from "./SettingsParts";

export function ShortcutsPane() {
  const groups: { title: string; rows: [string, string[]][] }[] = [
    {
      title: "Navigation",
      rows: [
        ["Toggle sidebar", ["⌘", "B"]],
        ["Open request", ["⌘", "O"]],
        ["Open settings", ["⌘", ","]],
        ["Focus URL", ["⌘", "L"]],
      ],
    },
    {
      title: "Requests",
      rows: [
        ["New request", ["⌘", "N"]],
        ["New folder", ["⌘", "⇧", "N"]],
        ["Send", ["⌘", "↵"]],
        ["Save", ["⌘", "S"]],
        ["Duplicate tab", ["⌘", "D"]],
        ["Close tab", ["⌘", "W"]],
      ],
    },
    {
      title: "Variables settings",
      rows: [
        ["New variable", ["⌘", "N"]],
        ["Duplicate variable", ["⌘", "D"]],
        ["Delete variable", ["⌘", "⌫"]],
        ["New environment", ["⌘", "⇧", "N"]],
        ["Duplicate environment", ["⌘", "⇧", "D"]],
        ["Import environment", ["⌘", "I"]],
      ],
    },
    {
      title: "Collections settings",
      rows: [
        ["New collection", ["⌘", "N"]],
        ["Import collection", ["⌘", "I"]],
        ["Export collection", ["⌘", "E"]],
        ["Delete collection", ["⌘", "⌫"]],
      ],
    },
  ];

  return (
    <div>
      <SectionTitle title="Keyboard shortcuts" />
      <div className="grid gap-x-8 gap-y-4 min-[50rem]:grid-cols-2">
        {groups.map((group) => (
          <section key={group.title}>
            <h3 className="mb-1 text-sm font-semibold">{group.title}</h3>
            {group.rows.map(([label, keys]) => (
              <div
                key={label}
                className="flex min-h-7 items-center gap-3 border-b py-1 last:border-b-0"
              >
                <div className="flex-1 text-sm">{label}</div>
                <div className="flex gap-1">
                  {keys.map((key) => (
                    <kbd
                      key={key}
                      className="app-mono grid h-5 min-w-5 place-items-center rounded-md border bg-muted px-1 text-xs"
                    >
                      {key}
                    </kbd>
                  ))}
                </div>
              </div>
            ))}
          </section>
        ))}
      </div>
    </div>
  );
}
