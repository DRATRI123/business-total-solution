import { LoaderCircle, type LucideIcon } from "lucide-react";
import { Slot } from "radix-ui";
import type { ComponentProps } from "react";
import { cn } from "./cn";

const VARIANTS = {
  primary: "bg-brand text-on-brand hover:bg-brand-hover",
  secondary: "border border-line-strong/60 bg-surface text-ink hover:border-line-strong hover:bg-sunken",
  ghost: "text-ink-2 hover:bg-sunken hover:text-ink",
  danger: "bg-bad text-white hover:bg-bad-hover dark:text-on-brand",
  link: "h-auto! px-0! text-brand-ink underline decoration-line-strong underline-offset-4 hover:decoration-current",
};

export interface ButtonProps extends ComponentProps<"button"> {
  variant?: keyof typeof VARIANTS;
  size?: "sm" | "md" | "lg";
  icon?: LucideIcon;
  /** Shows progress and blocks another press; the label stays, so the width does not jump. */
  pending?: boolean;
  asChild?: boolean;
}

export function buttonClass(variant: keyof typeof VARIANTS = "secondary", size: "sm" | "md" | "lg" = "md") {
  return cn(
    "inline-flex shrink-0 items-center justify-center gap-2 rounded-md font-[560] whitespace-nowrap transition-colors select-none",
    "disabled:pointer-events-none disabled:opacity-50 aria-disabled:pointer-events-none aria-disabled:opacity-50",
    size === "sm" && "h-8 px-2.5 text-sm pointer-coarse:h-10",
    size === "md" && "h-9 px-3.5 text-base pointer-coarse:h-11",
    size === "lg" && "h-12 px-5 text-lg",
    VARIANTS[variant],
  );
}

export function Button({
  variant,
  size,
  icon: Icon,
  pending = false,
  asChild,
  className,
  children,
  disabled,
  type = "button",
  ...props
}: ButtonProps) {
  if (asChild) {
    return (
      <Slot.Root className={cn(buttonClass(variant, size), className)} {...props}>
        {children}
      </Slot.Root>
    );
  }
  return (
    <button
      type={type}
      className={cn(buttonClass(variant, size), className)}
      disabled={disabled || pending}
      aria-busy={pending || undefined}
      {...props}
    >
      {pending ? (
        <LoaderCircle aria-hidden className="size-4 animate-spin" />
      ) : (
        Icon && <Icon aria-hidden className="size-4" strokeWidth={1.9} />
      )}
      {children}
    </button>
  );
}

export function IconButton({
  label,
  icon: Icon,
  className,
  ...props
}: Omit<ComponentProps<"button">, "children"> & { label: string; icon: LucideIcon }) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      className={cn(
        "inline-flex size-9 shrink-0 items-center justify-center rounded-md text-ink-2 transition-colors hover:bg-sunken hover:text-ink disabled:pointer-events-none disabled:opacity-40 pointer-coarse:size-11",
        className,
      )}
      {...props}
    >
      <Icon aria-hidden className="size-[1.15rem]" strokeWidth={1.8} />
    </button>
  );
}
