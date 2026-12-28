import { STATES, stateLabel } from "@businessos/format";
import { Button, Notice } from "@businessos/ui";
import type { ReactNode } from "react";
import { Link, Navigate, useNavigate, useSearchParams } from "react-router";
import { z } from "zod";
import { api, resumeSession } from "../lib/api";
import { ApiFormView, FormGrid, SelectField, SubmitButton, TextField, useApiForm } from "../lib/forms";
import { useDocumentTitle } from "../lib/hooks";
import * as s from "../lib/schema";
import { useSession } from "../lib/session-store";

/** The left side is a page of the ledger this product replaces: ruled lines and the closing double rule. */
function AuthLayout({ title, children, footer }: { title: string; children: ReactNode; footer: ReactNode }) {
  useDocumentTitle(title);
  return (
    <div className="grid min-h-dvh bg-surface lg:grid-cols-[minmax(0,5fr)_minmax(0,6fr)]">
      <aside className="relative hidden overflow-hidden bg-nav text-nav-ink lg:block">
        <div
          aria-hidden
          className="absolute inset-0 bg-[repeating-linear-gradient(to_bottom,transparent_0_2.75rem,var(--nav-active)_2.75rem_calc(2.75rem+1px))]"
        />
        <div aria-hidden className="absolute inset-y-0 left-16 w-px bg-haldi/70" />
        <div className="relative flex h-full flex-col justify-end pr-10 pb-[calc(2.75rem*2)] pl-24">
          <p className="title-type max-w-md text-3xl leading-[2.75rem]">Every order, batch and rupee in one book.</p>
          <div aria-hidden className="mt-2 w-40 border-b-4 border-double border-haldi" />
        </div>
      </aside>
      <main className="flex flex-col justify-center px-5 py-10 sm:px-12">
        <div className="mx-auto w-full max-w-md">
          <p className="mb-8 flex items-center gap-2.5 font-[620]">
            <img src="/icon.svg" alt="" className="size-7 rounded-md" /> BusinessOS
          </p>
          <h1 className="title-type mb-6 text-2xl">{title}</h1>
          {children}
          <p className="mt-6 text-ink-2">{footer}</p>
        </div>
      </main>
    </div>
  );
}

/** Only paths inside this app, never `//elsewhere.example`. */
export const safeNext = (next: string | null) => (next && /^\/(?![/\\])/.test(next) ? next : "/");

export function LoginPage() {
  const session = useSession();
  const [params] = useSearchParams();
  const next = safeNext(params.get("next"));
  const state = useApiForm({
    schema: z.object({ email: s.email, password: z.string().min(1, "Required") }),
    defaults: { email: "", password: "" },
    submit: (v) => api.auth.login(v),
    onDone: () => {},
  });
  if (session.status === "ready") return <Navigate to={next} replace />;
  return (
    <AuthLayout
      title="Sign in"
      footer={
        <>
          New here?{" "}
          <Link to="/register" className="font-[560] text-brand-ink underline underline-offset-3">
            Register your organization
          </Link>
        </>
      }
    >
      {session.status === "anonymous" && session.expired && (
        <Notice tone="wait" className="mb-4">
          Your session has ended. Sign in again to continue.
        </Notice>
      )}
      {session.status === "unreachable" && (
        <Notice
          tone="bad"
          className="mb-4"
          action={
            <Button size="sm" onClick={() => void resumeSession()}>
              Try again
            </Button>
          }
        >
          {session.message}
        </Notice>
      )}
      <ApiFormView state={state}>
        <TextField name="email" label="Email" type="email" autoComplete="username" autoFocus required />
        <TextField name="password" label="Password" type="password" autoComplete="current-password" required />
        <SubmitButton state={state}>Sign in</SubmitButton>
      </ApiFormView>
    </AuthLayout>
  );
}

export function RegisterPage() {
  const session = useSession();
  const navigate = useNavigate();
  const state = useApiForm({
    schema: z.object({
      organization_name: s.text(),
      state_code: s.stateCode,
      gstin: s.optionalGstin,
      full_name: s.text(),
      email: s.email,
      password: s.password,
    }),
    defaults: { organization_name: "", state_code: "", gstin: "", full_name: "", email: "", password: "" },
    submit: (v) => api.auth.register(v),
    onDone: () => void navigate("/", { replace: true }),
  });
  if (session.status === "ready") return <Navigate to="/" replace />;
  return (
    <AuthLayout
      title="Register your organization"
      footer={
        <>
          Already registered?{" "}
          <Link to="/login" className="font-[560] text-brand-ink underline underline-offset-3">
            Sign in
          </Link>
        </>
      }
    >
      <ApiFormView state={state}>
        <TextField name="organization_name" label="Business name" autoComplete="organization" autoFocus required />
        <FormGrid>
          <SelectField
            name="state_code"
            label="State"
            required
            placeholder="Choose a state"
            hint="Where goods are sent from; decides CGST and SGST or IGST."
            options={STATES.map(([code]) => [code, stateLabel(code)] as const)}
          />
          <TextField
            name="gstin"
            label="GSTIN"
            hint="Blank if you are not registered: invoices then carry no GST."
            maxLength={15}
            className="[&_input]:uppercase"
          />
        </FormGrid>
        <TextField name="full_name" label="Your name" autoComplete="name" required />
        <TextField name="email" label="Email" type="email" autoComplete="username" required />
        <TextField
          name="password"
          label="Password"
          type="password"
          autoComplete="new-password"
          hint="At least 10 characters."
          required
        />
        <SubmitButton state={state}>Register</SubmitButton>
      </ApiFormView>
    </AuthLayout>
  );
}
