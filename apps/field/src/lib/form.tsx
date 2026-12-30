import { Notice, toast } from "@businessos/ui";
import { useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { explain, sentence } from "./labels";
import { Failure } from "./native";

type Values = Record<string, string>;
type Errors<V> = Partial<Record<keyof V, string>>;

/**
 * A small form. The Rust side validates and names the field; `check` only catches what it could not even read,
 * such as an amount that is not a number.
 */
export function useForm<V extends Values>(
  initial: V,
  submit: (values: V, id: string) => Promise<unknown>,
  check?: (values: V) => Errors<V>,
) {
  const [values, setValues] = useState(initial);
  const [errors, setErrors] = useState<Errors<V>>({});
  const [problem, setProblem] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  // One id per form, so that pressing twice cannot make two records.
  const [id] = useState(() => crypto.randomUUID());
  const ref = useRef<HTMLFormElement>(null);
  useEffect(() => {
    if (Object.keys(errors).length) ref.current?.querySelector<HTMLElement>("[aria-invalid=true]")?.focus();
  }, [errors]);

  const onSubmit = async (e: FormEvent) => {
    e.preventDefault();
    e.stopPropagation();
    if (pending) return;
    const found = check?.(values) ?? {};
    setErrors(found);
    setProblem(null);
    if (Object.keys(found).length) return;
    setPending(true);
    try {
      await submit(values, id);
    } catch (e) {
      const { field, problem } = (e instanceof Failure && e.code === "INVALID" ? e.detail : {}) as Values;
      if (field && problem && field in values) setErrors({ [field]: sentence(problem) } as Errors<V>);
      else setProblem(explain(e));
    } finally {
      setPending(false);
    }
  };
  return {
    values,
    pending,
    problem,
    set: (change: Partial<V>) => setValues((v) => ({ ...v, ...change })),
    /** For a text box or select. */
    bind: (name: keyof V & string) => ({
      value: values[name],
      onChange: (e: { target: { value: string } }) => {
        setValues((v) => ({ ...v, [name]: e.target.value }));
        setErrors((x) => ({ ...x, [name]: undefined }));
      },
    }),
    error: (name: keyof V) => errors[name],
    form: { ref, onSubmit: (e: FormEvent) => void onSubmit(e), noValidate: true },
  };
}

export const Problem = ({ children }: { children: ReactNode }) =>
  children ? <Notice tone="bad">{children}</Notice> : null;

export const blank = (v: string) => v.trim() || null;

/** At the top: at the bottom of a phone it would cover the button of the next form. */
export const tell = (message: string, kind: "success" | "error" = "success") =>
  toast[kind](message, { position: "top-center", duration: kind === "error" ? 6000 : 2000 });
