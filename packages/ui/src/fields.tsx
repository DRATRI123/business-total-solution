import { Check, ChevronDown, Search, X } from "lucide-react";
import { Checkbox as RCheckbox } from "radix-ui";
import { createContext, useContext, useId, type ComponentProps, type ReactNode } from "react";
import { cn } from "./cn";

interface FieldState {
  id: string;
  describedBy?: string;
  invalid: boolean;
  required?: boolean;
}
const FieldContext = createContext<FieldState | null>(null);

export interface FieldProps {
  label: ReactNode;
  hint?: ReactNode;
  error?: string;
  required?: boolean;
  /** Keeps the label for screen readers only, e.g. inside an editable table with column heads. */
  hideLabel?: boolean;
  className?: string;
  children: ReactNode;
}

/** Ties label, hint and error to the control inside it. */
export function Field({ label, hint, error, required, hideLabel, className, children }: FieldProps) {
  const id = useId();
  const describedBy = [hint && `${id}-hint`, error && `${id}-error`].filter(Boolean).join(" ") || undefined;
  return (
    <div className={cn("flex min-w-0 flex-col gap-1", className)}>
      <label htmlFor={id} className={cn("text-sm font-[560] text-ink-2", hideLabel && "sr-only")}>
        {label}
        {required && (
          <span aria-hidden className="text-bad-ink">
            {" *"}
          </span>
        )}
      </label>
      <FieldContext value={{ id, describedBy, invalid: !!error, required }}>{children}</FieldContext>
      {hint && (
        <p id={`${id}-hint`} className="text-xs text-ink-3">
          {hint}
        </p>
      )}
      {error && (
        <p id={`${id}-error`} className="text-xs font-[560] text-bad-ink">
          {error}
        </p>
      )}
    </div>
  );
}

function useControl() {
  const field = useContext(FieldContext);
  if (!field) return {};
  return {
    id: field.id,
    "aria-describedby": field.describedBy,
    "aria-invalid": field.invalid || undefined,
    "aria-required": field.required || undefined,
  };
}
export const useFieldControl = useControl;

export const inputClass =
  "h-9 w-full min-w-0 rounded-md border border-line-strong/70 bg-surface px-2.5 text-base text-ink transition-colors placeholder:text-ink-3 hover:border-line-strong focus-visible:border-brand focus-visible:outline-1 focus-visible:-outline-offset-1 disabled:bg-sunken disabled:text-ink-3 aria-invalid:border-bad pointer-coarse:h-11 pointer-coarse:text-[1rem]";

export function Input({ className, type = "text", ...props }: ComponentProps<"input">) {
  return <input {...useControl()} type={type} autoComplete="off" className={cn(inputClass, className)} {...props} />;
}

/** Amounts and quantities: a text box, because number inputs lose digits and change on scroll. */
export function DecimalInput({ className, prefix, ...props }: ComponentProps<"input"> & { prefix?: string }) {
  const input = <Input inputMode="decimal" className={cn("num text-right", prefix && "pl-7", className)} {...props} />;
  if (!prefix) return input;
  return (
    <span className="relative block">
      <span aria-hidden className="pointer-events-none absolute inset-y-0 left-2.5 flex items-center text-ink-3">
        {prefix}
      </span>
      {input}
    </span>
  );
}

export function Textarea({ className, ...props }: ComponentProps<"textarea">) {
  return <textarea {...useControl()} rows={3} className={cn(inputClass, "h-auto! py-2", className)} {...props} />;
}

/** Native select: keyboard, screen reader and phone behaviour come from the platform. */
export function Select({
  className,
  options,
  placeholder,
  ...props
}: Omit<ComponentProps<"select">, "children"> & {
  options: readonly (readonly [value: string, label: string])[];
  placeholder?: string;
}) {
  return (
    <span className="relative block min-w-0">
      <select {...useControl()} className={cn(inputClass, "appearance-none truncate pr-8", className)} {...props}>
        {placeholder !== undefined && <option value="">{placeholder}</option>}
        {options.map(([value, label]) => (
          <option key={value} value={value}>
            {label}
          </option>
        ))}
      </select>
      <ChevronDown
        aria-hidden
        className="pointer-events-none absolute top-1/2 right-2.5 size-4 -translate-y-1/2 text-ink-3"
      />
    </span>
  );
}

export function Checkbox({
  label,
  hint,
  className,
  ...props
}: Omit<ComponentProps<typeof RCheckbox.Root>, "children"> & { label: ReactNode; hint?: ReactNode }) {
  const id = useId();
  return (
    <div className={cn("flex items-start gap-2.5", className)}>
      <RCheckbox.Root
        id={id}
        aria-describedby={hint ? `${id}-hint` : undefined}
        className="mt-0.5 flex size-[1.15rem] shrink-0 items-center justify-center rounded-sm border border-line-strong bg-surface text-on-brand transition-colors hover:border-brand disabled:opacity-50 data-[state=checked]:border-brand data-[state=checked]:bg-brand"
        {...props}
      >
        <RCheckbox.Indicator>
          <Check aria-hidden className="size-3.5" strokeWidth={3} />
        </RCheckbox.Indicator>
      </RCheckbox.Root>
      <div className="min-w-0">
        <label htmlFor={id} className="block text-base select-none">
          {label}
        </label>
        {hint && (
          <p id={`${id}-hint`} className="text-xs text-ink-3">
            {hint}
          </p>
        )}
      </div>
    </div>
  );
}

export function SearchInput({
  value,
  onValueChange,
  label,
  className,
  ...props
}: Omit<ComponentProps<"input">, "onChange" | "value"> & {
  value: string;
  onValueChange: (v: string) => void;
  label: string;
}) {
  return (
    <span className={cn("relative block", className)}>
      <Search
        aria-hidden
        className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-ink-3"
      />
      <input
        type="text"
        role="searchbox"
        aria-label={label}
        placeholder={label}
        autoComplete="off"
        value={value}
        onChange={(e) => onValueChange(e.target.value)}
        className={cn(inputClass, "pr-8 pl-8")}
        {...props}
      />
      {value && (
        <button
          type="button"
          aria-label="Clear search"
          onClick={() => onValueChange("")}
          className="absolute top-1/2 right-1.5 flex size-6 -translate-y-1/2 items-center justify-center rounded-sm text-ink-3 hover:text-ink"
        >
          <X aria-hidden className="size-4" />
        </button>
      )}
    </span>
  );
}
