import { Command } from "cmdk";
import { Search, type LucideIcon } from "lucide-react";
import { Dialog } from "radix-ui";
import { useState } from "react";

export interface PaletteItem {
  id: string;
  label: string;
  detail?: string;
  icon?: LucideIcon;
  /** Extra words that should find it. */
  keywords?: string[];
  shortcut?: string;
  onSelect: () => void;
}
export interface PaletteGroup {
  heading: string;
  items: PaletteItem[];
  /** Results of a server search: already filtered. */
  remote?: boolean;
}

export function CommandPalette({
  open,
  onOpenChange,
  query,
  onQueryChange,
  groups,
  loading,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  query: string;
  onQueryChange: (q: string) => void;
  groups: PaletteGroup[];
  loading?: boolean;
}) {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const visible = groups
    .map((g) => ({
      ...g,
      items: g.remote
        ? g.items
        : g.items.filter((i) => {
            const text = [i.label, i.detail, ...(i.keywords ?? [])].join(" ").toLowerCase();
            return words.every((w) => text.includes(w));
          }),
    }))
    .filter((g) => g.items.length > 0);
  const ids = visible.flatMap((g) => g.items.map((i) => i.id));
  const [active, setActive] = useState("");
  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 z-40 animate-[ui-fade_.12s_ease-out] bg-[#1a0d1e]/45" />
        <Dialog.Content
          aria-describedby={undefined}
          className="fixed inset-x-3 top-[12dvh] z-50 mx-auto max-w-xl animate-[ui-fade_.12s_ease-out] overflow-hidden rounded-lg bg-surface shadow-pop outline-none"
        >
          <Dialog.Title className="sr-only">Search and commands</Dialog.Title>
          <Command
            shouldFilter={false}
            label="Search and commands"
            value={ids.includes(active) ? active : (ids[0] ?? "")}
            onValueChange={setActive}
          >
            <div className="flex items-center gap-3 border-b border-line px-4">
              <Search aria-hidden className="size-4 text-ink-3" />
              <Command.Input
                value={query}
                onValueChange={onQueryChange}
                placeholder="Go to a page, or find a customer, product or order"
                className="h-13 w-full bg-transparent text-lg outline-none placeholder:text-ink-3"
              />
            </div>
            <Command.List className="max-h-[56dvh] overflow-y-auto p-1.5">
              {visible.map((g) => (
                <Command.Group
                  key={g.heading}
                  heading={g.heading}
                  className="**:[[cmdk-group-heading]]:px-2.5 **:[[cmdk-group-heading]]:pt-2.5 **:[[cmdk-group-heading]]:pb-1 **:[[cmdk-group-heading]]:text-xs **:[[cmdk-group-heading]]:font-[600] **:[[cmdk-group-heading]]:text-ink-3"
                >
                  {g.items.map(({ id, label, detail, icon: Icon, shortcut, onSelect }) => (
                    <Command.Item
                      key={id}
                      value={id}
                      onSelect={() => {
                        onOpenChange(false);
                        onSelect();
                      }}
                      className="flex cursor-pointer items-center gap-3 rounded-md px-2.5 py-2 data-[selected=true]:bg-brand-soft"
                    >
                      {Icon && <Icon aria-hidden className="size-4 shrink-0 text-ink-3" />}
                      <span className="min-w-0 flex-1 truncate">
                        {label}
                        {detail && <span className="ml-2 text-sm text-ink-3">{detail}</span>}
                      </span>
                      {shortcut && <span className="text-xs text-ink-3">{shortcut}</span>}
                    </Command.Item>
                  ))}
                </Command.Group>
              ))}
              {loading && (
                <Command.Loading>
                  <span className="block px-3 py-3 text-sm text-ink-3">Searching records</span>
                </Command.Loading>
              )}
              {visible.length === 0 && !loading && (
                <Command.Empty className="px-3 py-8 text-center text-ink-2">Nothing matches “{query}”.</Command.Empty>
              )}
            </Command.List>
          </Command>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
