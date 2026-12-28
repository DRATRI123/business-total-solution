import { EllipsisVertical, X, type LucideIcon } from "lucide-react";
import { AlertDialog, Dialog as RDialog, DropdownMenu, Tabs as RTabs } from "radix-ui";
import { useState, type ReactNode } from "react";
import { Button, IconButton } from "./button";
import { cn } from "./cn";

const overlay = "fixed inset-0 z-40 bg-[#1a0d1e]/45 animate-[ui-fade_.15s_ease-out] print:hidden";

export interface DialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: ReactNode;
  description?: ReactNode;
  children: ReactNode;
  /** `sheet` slides in from the side and suits longer forms. */
  kind?: "dialog" | "sheet";
  size?: "sm" | "md" | "lg" | "xl";
}

export function Dialog({
  open,
  onOpenChange,
  title,
  description,
  children,
  kind = "dialog",
  size = "md",
}: DialogProps) {
  const width = { sm: "sm:max-w-sm", md: "sm:max-w-lg", lg: "sm:max-w-2xl", xl: "sm:max-w-4xl" }[size];
  return (
    <RDialog.Root open={open} onOpenChange={onOpenChange}>
      <RDialog.Portal>
        <RDialog.Overlay className={overlay} />
        <RDialog.Content
          {...(description ? {} : { "aria-describedby": undefined })}
          // A stray click must not throw away what was typed.
          onPointerDownOutside={(e) => e.preventDefault()}
          className={cn(
            "fixed z-50 flex flex-col overflow-hidden bg-surface text-ink shadow-pop outline-none print:hidden",
            kind === "dialog"
              ? "inset-x-0 bottom-0 max-h-[92dvh] animate-[ui-rise_.18s_ease-out] rounded-t-lg sm:top-1/2 sm:bottom-auto sm:mx-auto sm:max-h-[88dvh] sm:w-[calc(100%-2rem)] sm:-translate-y-1/2 sm:rounded-lg"
              : "inset-y-0 right-0 w-full animate-[ui-side_.22s_cubic-bezier(.2,.8,.2,1)]",
            width,
          )}
        >
          <header className="flex items-start gap-3 border-b border-line px-5 py-4">
            <div className="min-w-0 flex-1">
              <RDialog.Title className="title-type text-lg">{title}</RDialog.Title>
              {description && (
                <RDialog.Description className="mt-0.5 text-sm text-ink-2">{description}</RDialog.Description>
              )}
            </div>
            <RDialog.Close asChild>
              <IconButton label="Close" icon={X} className="-mt-1 -mr-2" />
            </RDialog.Close>
          </header>
          <div className="flex min-h-0 flex-1 flex-col overflow-y-auto px-5 py-5">{children}</div>
        </RDialog.Content>
      </RDialog.Portal>
    </RDialog.Root>
  );
}

/** Buttons at the end of a dialog form; stays in view while the body scrolls. */
export function DialogActions({ children }: { children: ReactNode }) {
  return (
    <div className="sticky -bottom-5 -mx-5 mt-auto -mb-5 flex flex-wrap justify-end gap-2 border-t border-line bg-surface px-5 py-3.5">
      {children}
    </div>
  );
}

export interface ConfirmProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  description: ReactNode;
  confirmLabel: string;
  cancelLabel?: string;
  danger?: boolean;
  /** The dialog stays open, with the error, when this rejects. */
  onConfirm: () => Promise<unknown> | void;
  describeError?: (e: unknown) => string;
  children?: ReactNode;
}

export function ConfirmDialog(props: ConfirmProps) {
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const close = (open: boolean) => {
    if (pending) return;
    setError(null);
    props.onOpenChange(open);
  };
  return (
    <AlertDialog.Root open={props.open} onOpenChange={close}>
      <AlertDialog.Portal>
        <AlertDialog.Overlay className={overlay} />
        <AlertDialog.Content className="fixed inset-x-4 top-1/2 z-50 mx-auto max-w-md -translate-y-1/2 animate-[ui-fade_.15s_ease-out] rounded-lg bg-surface p-5 shadow-pop outline-none print:hidden">
          <AlertDialog.Title className="title-type text-lg">{props.title}</AlertDialog.Title>
          <AlertDialog.Description asChild>
            <div className="mt-1.5 text-base text-ink-2">{props.description}</div>
          </AlertDialog.Description>
          {props.children && <div className="mt-4">{props.children}</div>}
          {error && (
            <p role="alert" className="mt-3 rounded-md bg-bad-soft px-3 py-2 text-sm text-bad-ink">
              {error}
            </p>
          )}
          <div className="mt-5 flex justify-end gap-2">
            <AlertDialog.Cancel asChild>
              <Button disabled={pending}>{props.cancelLabel ?? "Go back"}</Button>
            </AlertDialog.Cancel>
            <Button
              variant={props.danger ? "danger" : "primary"}
              pending={pending}
              onClick={async () => {
                setPending(true);
                setError(null);
                try {
                  await props.onConfirm();
                  props.onOpenChange(false);
                } catch (e) {
                  setError(props.describeError?.(e) ?? (e instanceof Error ? e.message : String(e)));
                } finally {
                  setPending(false);
                }
              }}
            >
              {props.confirmLabel}
            </Button>
          </div>
        </AlertDialog.Content>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}

export interface MenuItem {
  label: string;
  icon?: LucideIcon;
  onSelect: () => void;
  danger?: boolean;
}

export function Menu({ label, items, trigger }: { label: string; items: MenuItem[]; trigger?: ReactNode }) {
  if (items.length === 0) return null;
  return (
    <DropdownMenu.Root>
      <DropdownMenu.Trigger asChild>
        {trigger ?? <IconButton label={label} icon={EllipsisVertical} />}
      </DropdownMenu.Trigger>
      <DropdownMenu.Portal>
        <DropdownMenu.Content
          align="end"
          sideOffset={4}
          className="z-50 min-w-48 animate-[ui-fade_.1s_ease-out] rounded-md border border-line bg-surface p-1 shadow-pop"
        >
          {items.map(({ label, icon: Icon, onSelect, danger }) => (
            <DropdownMenu.Item
              key={label}
              onSelect={onSelect}
              className={cn(
                "flex cursor-pointer items-center gap-2.5 rounded-sm px-2.5 py-1.5 text-base outline-none data-highlighted:bg-sunken pointer-coarse:py-2.5",
                danger && "text-bad-ink",
              )}
            >
              {Icon && <Icon aria-hidden className="size-4 text-ink-3" />}
              {label}
            </DropdownMenu.Item>
          ))}
        </DropdownMenu.Content>
      </DropdownMenu.Portal>
    </DropdownMenu.Root>
  );
}

export function Tabs<K extends string>({
  tabs,
  value,
  onValueChange,
  label,
  children,
}: {
  tabs: readonly (readonly [K, string])[];
  value: K;
  onValueChange: (v: K) => void;
  label: string;
  children: ReactNode;
}) {
  return (
    <RTabs.Root value={value} onValueChange={(v) => onValueChange(v as K)}>
      <RTabs.List aria-label={label} className="mb-5 flex gap-5 overflow-x-auto border-b border-line print:hidden">
        {tabs.map(([key, text]) => (
          <RTabs.Trigger
            key={key}
            value={key}
            className="-mb-px border-b-2 border-transparent py-2 whitespace-nowrap text-ink-2 hover:text-ink focus-visible:outline-offset-[-2px] data-[state=active]:border-brand data-[state=active]:font-[600] data-[state=active]:text-ink"
          >
            {text}
          </RTabs.Trigger>
        ))}
      </RTabs.List>
      <RTabs.Content value={value} className="outline-none">
        {children}
      </RTabs.Content>
    </RTabs.Root>
  );
}
