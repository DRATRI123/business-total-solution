import { Command } from "cmdk";
import { ChevronsUpDown, X } from "lucide-react";
import { Popover } from "radix-ui";
import { useEffect, useEffectEvent, useRef, useState, type ReactNode, type Ref } from "react";
import { cn } from "./cn";
import { inputClass, useFieldControl } from "./fields";

export interface ComboboxProps<T> {
  /** Text of the current choice, or null. */
  selected: string | null;
  onSelect: (item: T) => void;
  onClear?: () => void;
  query: string;
  onQueryChange: (q: string) => void;
  items: readonly T[] | undefined;
  itemKey: (item: T) => string;
  renderItem: (item: T) => ReactNode;
  loading?: boolean;
  /** The items still belong to an earlier query. */
  stale?: boolean;
  error?: string | null;
  placeholder: string;
  searchLabel: string;
  disabled?: boolean;
  triggerRef?: Ref<HTMLButtonElement>;
  /** Extra action under the list, e.g. "New customer". */
  footer?: ReactNode;
}

/** Search-as-you-type picker; the caller runs the search. */
export function Combobox<T>({ triggerRef, ...props }: ComboboxProps<T>) {
  const [open, setOpen] = useState(false);
  const control = useFieldControl();
  const { items, stale } = props;
  const keys = items?.map(props.itemKey) ?? [];
  const [active, setActive] = useState("");
  const current = stale ? "" : keys.includes(active) ? active : (keys[0] ?? "");
  // Enter pressed before the results arrived, as barcode scanners do.
  const waiting = useRef(false);
  const choose = (item: T) => {
    props.onSelect(item);
    setOpen(false);
    props.onQueryChange("");
  };
  const settle = useEffectEvent(() => {
    if (!waiting.current) return;
    waiting.current = false;
    if (open && items?.length === 1) choose(items[0]!);
  });
  useEffect(() => {
    if (stale || !items) return;
    const timer = setTimeout(settle);
    return () => clearTimeout(timer);
  }, [stale, items]);
  return (
    <Popover.Root
      open={open}
      onOpenChange={(o) => {
        setOpen(o);
        waiting.current = false;
        if (!o) props.onQueryChange("");
      }}
    >
      <span className="relative block min-w-0">
        <Popover.Trigger asChild>
          <button
            {...control}
            aria-required={undefined}
            ref={triggerRef}
            type="button"
            aria-haspopup="dialog"
            aria-label={control.id ? undefined : props.searchLabel}
            disabled={props.disabled}
            className={cn(
              inputClass,
              "flex items-center text-left",
              props.selected && props.onClear ? "pr-14" : "pr-8",
            )}
          >
            <span className={cn("truncate", !props.selected && "text-ink-3")}>
              {props.selected ?? props.placeholder}
            </span>
          </button>
        </Popover.Trigger>
        <ChevronsUpDown
          aria-hidden
          className="pointer-events-none absolute top-1/2 right-2.5 size-4 -translate-y-1/2 text-ink-3"
        />
        {props.selected && props.onClear && !props.disabled && (
          <button
            type="button"
            aria-label="Clear"
            onClick={props.onClear}
            className="absolute top-1/2 right-8 flex size-6 -translate-y-1/2 items-center justify-center rounded-sm text-ink-3 hover:text-ink"
          >
            <X aria-hidden className="size-4" />
          </button>
        )}
      </span>
      <Popover.Portal>
        <Popover.Content
          align="start"
          sideOffset={4}
          className="z-50 w-[max(var(--radix-popover-trigger-width),18rem)] max-w-[calc(100vw-2rem)] overflow-hidden rounded-md border border-line bg-surface shadow-pop"
        >
          <Command
            shouldFilter={false}
            label={props.searchLabel}
            value={current}
            onValueChange={setActive}
            onKeyDownCapture={(e) => {
              // cmdk keeps an old row selected while new results load, so it must not see Enter.
              if (e.key !== "Enter" || e.nativeEvent.isComposing || !(e.target instanceof HTMLInputElement)) return;
              e.preventDefault();
              e.stopPropagation();
              waiting.current = !!stale;
              const item = stale ? undefined : items?.[keys.indexOf(current)];
              if (item) choose(item);
            }}
          >
            <Command.Input
              autoFocus
              value={props.query}
              onValueChange={props.onQueryChange}
              placeholder={props.searchLabel}
              className="h-10 w-full border-b border-line bg-surface px-3 text-base outline-none placeholder:text-ink-3 pointer-coarse:h-12 pointer-coarse:text-[1rem]"
            />
            <Command.List className="max-h-72 overflow-y-auto p-1">
              {props.error ? (
                <p role="alert" className="px-3 py-4 text-sm text-bad-ink">
                  {props.error}
                </p>
              ) : items === undefined || props.loading ? (
                <Command.Loading>
                  <span className="block px-3 py-4 text-sm text-ink-3">Searching</span>
                </Command.Loading>
              ) : (
                items.length === 0 && (
                  <Command.Empty className="px-3 py-4 text-sm text-ink-2">
                    {props.query ? `Nothing matches “${props.query}”.` : "Nothing to choose from yet."}
                  </Command.Empty>
                )
              )}
              {!props.error &&
                items?.map((item) => (
                  <Command.Item
                    key={props.itemKey(item)}
                    value={props.itemKey(item)}
                    onSelect={() => choose(item)}
                    className="cursor-pointer rounded-sm px-2.5 py-1.5 data-[selected=true]:bg-brand-soft pointer-coarse:py-2.5"
                  >
                    {props.renderItem(item)}
                  </Command.Item>
                ))}
            </Command.List>
            {props.footer && <div className="border-t border-line p-1">{props.footer}</div>}
          </Command>
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}
