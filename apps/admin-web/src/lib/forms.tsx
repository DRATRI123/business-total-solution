import { ApiError } from "@businessos/api-client";
import { Button, Checkbox, DecimalInput, Field, Input, Select, Textarea, toast, type FieldProps } from "@businessos/ui";
import { zodResolver } from "@hookform/resolvers/zod";
import { useEffect, useRef, useState, type ComponentProps, type ReactNode } from "react";
import {
  FormProvider,
  get,
  useController,
  useForm,
  type DefaultValues,
  type FieldValues,
  type Path,
  type UseFormReturn,
} from "react-hook-form";
import { useBlocker } from "react-router";
import type { z } from "zod";
import { errorMessage, refreshAll, sentence } from "./api";
import { useIntent } from "./hooks";
import { ConfirmDialog, Notice } from "@businessos/ui";

/** `items[0].quantity` and `items.0.quantity` both name the same field. */
const fieldPath = (key: string) => key.replace(/\[(\w+)\]/g, ".$1");

/** Puts the server's field problems on the fields; returns what has no field on this form. */
export function applyFieldErrors<V extends FieldValues>(
  form: Pick<UseFormReturn<V>, "getValues" | "setError">,
  error: ApiError,
  rename: (key: string) => string = (k) => k,
) {
  const rest: string[] = [];
  let focused = false;
  for (const [key, problem] of Object.entries(error.fields)) {
    const path = fieldPath(rename(key));
    if (get(form.getValues(), path) === undefined) rest.push(sentence(`${key.replace(/_/g, " ")} ${problem}`));
    else {
      form.setError(path as Path<V>, { type: "server", message: sentence(problem) }, { shouldFocus: !focused });
      focused = true;
    }
  }
  return rest;
}

interface Options<S extends z.ZodType<FieldValues, FieldValues>, R> {
  schema: S;
  defaults: z.input<S>;
  /** `intent` stays the same until a submit succeeds; send it as the record id or idempotency key. */
  submit: (values: z.output<S>, intent: string) => Promise<R>;
  onDone: (result: R) => void;
  success?: string | ((result: R) => string);
  /** Maps an API field name to this form's field name where they differ. */
  rename?: (key: string) => string;
}

export function useApiForm<S extends z.ZodType<FieldValues, FieldValues>, R>({
  schema,
  defaults,
  submit,
  onDone,
  success,
  rename,
}: Options<S, R>) {
  const form = useForm<z.input<S>, unknown, z.output<S>>({
    resolver: zodResolver(schema as never) as never,
    defaultValues: defaults as DefaultValues<z.input<S>>,
  });
  const intent = useIntent();
  const [problem, setProblem] = useState<string[] | null>(null);
  const saved = useRef(false);

  const onSubmit = form.handleSubmit(async (values) => {
    setProblem(null);
    try {
      const result = await submit(values, intent.current());
      intent.renew();
      saved.current = true;
      if (success) toast.success(typeof success === "function" ? success(result) : success);
      refreshAll();
      onDone(result);
    } catch (e) {
      const isValidation = e instanceof ApiError && e.code === "VALIDATION_FAILED";
      const rest = e instanceof ApiError ? applyFieldErrors(form, e, rename) : [];
      if (isValidation && Object.keys(e.fields).length > 0) {
        setProblem(rest.length ? rest : ["Some fields need attention."]);
      } else setProblem([errorMessage(e)]);
    }
  });
  return { form, onSubmit, problem, pending: form.formState.isSubmitting, saved };
}
export type ApiForm = {
  form: UseFormReturn<never, unknown, never>;
  onSubmit: (e?: React.BaseSyntheticEvent) => Promise<void>;
  problem: string[] | null;
  pending: boolean;
  saved: React.RefObject<boolean>;
};

/**
 * Form element, server error banner and, for `guard`, a warning before typed data is lost.
 */
export function ApiFormView({
  state,
  children,
  guard,
  className = "flex flex-col gap-4",
}: {
  // The form's own value type does not matter here; fields find it through context.
  state: Omit<ApiForm, "form"> & { form: unknown };
  children: ReactNode;
  guard?: boolean;
  className?: string;
}) {
  const form = state.form as UseFormReturn;
  return (
    <FormProvider {...form}>
      <form
        noValidate
        onSubmit={(e) => {
          // Dialog forms are React children of page forms; their submit must not bubble into them.
          e.stopPropagation();
          void state.onSubmit(e);
        }}
        className={className}
      >
        {state.problem && (
          <Notice tone="bad">
            {state.problem.map((p) => (
              <p key={p}>{p}</p>
            ))}
          </Notice>
        )}
        {children}
      </form>
      {guard && <UnsavedGuard dirty={form.formState.isDirty} saved={state.saved} />}
    </FormProvider>
  );
}

function UnsavedGuard({ dirty, saved }: { dirty: boolean; saved: React.RefObject<boolean> }) {
  const blocker = useBlocker(
    ({ currentLocation, nextLocation }) =>
      dirty && !saved.current && currentLocation.pathname !== nextLocation.pathname,
  );
  useEffect(() => {
    if (!dirty) return;
    const warn = (e: BeforeUnloadEvent) => {
      if (!saved.current) e.preventDefault();
    };
    window.addEventListener("beforeunload", warn);
    return () => window.removeEventListener("beforeunload", warn);
  }, [dirty, saved]);
  return (
    <ConfirmDialog
      open={blocker.state === "blocked"}
      onOpenChange={(open) => !open && blocker.state === "blocked" && blocker.reset()}
      title="Leave without saving?"
      description="What you entered on this page will be lost."
      cancelLabel="Keep editing"
      confirmLabel="Leave page"
      danger
      onConfirm={() => {
        if (blocker.state === "blocked") blocker.proceed();
      }}
    />
  );
}

type Wired = Omit<FieldProps, "children" | "error"> & { name: string };

function useWired(name: string) {
  const { field, fieldState } = useController({ name });
  return { field, error: fieldState.error?.message };
}

export function TextField({
  name,
  label,
  hint,
  required,
  hideLabel,
  className,
  ...input
}: Wired & Omit<ComponentProps<"input">, "name" | "required">) {
  const { field, error } = useWired(name);
  return (
    <Field {...{ label, hint, required, hideLabel, className, error }}>
      <Input {...input} {...field} />
    </Field>
  );
}
export function DecimalField({
  name,
  label,
  hint,
  required,
  hideLabel,
  className,
  prefix,
  ...input
}: Wired & Omit<ComponentProps<"input">, "name" | "required"> & { prefix?: string }) {
  const { field, error } = useWired(name);
  return (
    <Field {...{ label, hint, required, hideLabel, className, error }}>
      <DecimalInput prefix={prefix} {...input} {...field} />
    </Field>
  );
}
export function TextAreaField({
  name,
  label,
  hint,
  required,
  hideLabel,
  className,
  ...input
}: Wired & Omit<ComponentProps<"textarea">, "name" | "required">) {
  const { field, error } = useWired(name);
  return (
    <Field {...{ label, hint, required, hideLabel, className, error }}>
      <Textarea {...input} {...field} />
    </Field>
  );
}
export function SelectField({
  name,
  label,
  hint,
  required,
  hideLabel,
  className,
  ...select
}: Wired & Omit<ComponentProps<typeof Select>, "name" | "required">) {
  const { field, error } = useWired(name);
  return (
    <Field {...{ label, hint, required, hideLabel, className, error }}>
      <Select {...select} {...field} />
    </Field>
  );
}
export function CheckField({
  name,
  label,
  hint,
  disabled,
  className,
}: {
  name: string;
  label: ReactNode;
  hint?: ReactNode;
  disabled?: boolean;
  className?: string;
}) {
  const { field } = useWired(name);
  return (
    <Checkbox
      ref={field.ref}
      label={label}
      hint={hint}
      disabled={disabled}
      className={className}
      checked={field.value === true}
      onCheckedChange={(c) => field.onChange(c === true)}
      onBlur={field.onBlur}
    />
  );
}

/** For pickers: gives the child value, change handler and the wired label and error. */
export function CustomField({
  name,
  children,
  ...field
}: Wired & {
  children: (props: { value: string; onChange: (v: unknown) => void; ref: (el: unknown) => void }) => ReactNode;
}) {
  const { field: f, error } = useWired(name);
  return (
    <Field {...field} error={error}>
      {children({ value: f.value as string, onChange: f.onChange, ref: f.ref })}
    </Field>
  );
}

export function SubmitButton({
  state,
  children,
  disabled,
}: {
  state: { pending: boolean };
  children: ReactNode;
  disabled?: boolean;
}) {
  return (
    <Button type="submit" variant="primary" pending={state.pending} disabled={disabled}>
      {children}
    </Button>
  );
}

export function FormGrid({ children, className = "" }: { children: ReactNode; className?: string }) {
  return <div className={`grid gap-4 sm:grid-cols-2 ${className}`}>{children}</div>;
}
