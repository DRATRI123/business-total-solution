import { Button, Field, Input, Notice } from "@businessos/ui";
import { RotateCw } from "lucide-react";
import type { ReactNode } from "react";
import { APP, queryClient } from "../lib/data";
import { Problem, useForm } from "../lib/form";
import { native } from "../lib/native";
import { wrongPassword } from "../shell";

function Page({ title, children }: { title: string; children: ReactNode }) {
  return (
    <main className="flex min-h-dvh flex-col justify-center bg-surface px-5 py-10">
      <div className="mx-auto w-full max-w-md">
        <p className="mb-8 flex items-center gap-2.5 font-[620]">
          <img src="/icon.svg" alt="" className="size-7 rounded-md" /> BusinessOS
        </p>
        <h1 className="title-type mb-6 text-2xl">{title}</h1>
        {children}
      </div>
    </main>
  );
}

/** 127.0.0.1 is what the Windows program shows on the PC, so people type it on the phone. */
function notHere(server: string, e: unknown): never {
  const local = /^\s*(\w+:\/\/)?(127\.[\d.]+|localhost|\[::1\])([:/]|\s*$)/i.exec(server)?.[2];
  const kind = (e as { detail?: { kind?: string } }).detail?.kind;
  if (!local || kind !== "offline") throw e;
  throw new Error(
    `${local} always means this device itself, and no BusinessOS server runs on it. The single-computer Windows program cannot be used from a phone: enter the address of your BusinessOS server.`,
  );
}

export function SignIn({ server }: { server: string | null }) {
  const f = useForm({ server_url: server ?? "", email: "", password: "" }, async (v) => {
    const state = await native
      .signIn(v.server_url, v.email, v.password)
      .catch((e: unknown) => notHere(v.server_url, e))
      .catch(wrongPassword);
    queryClient.setQueryData(APP, state);
  });
  return (
    <Page title="Sign in">
      <form {...f.form} className="flex flex-col gap-4">
        <Problem>{f.problem}</Problem>
        <Field
          label="Server address"
          hint="Your administrator has it, for example erp.example.com"
          error={f.error("server_url")}
          required
        >
          <Input
            inputMode="url"
            autoCapitalize="none"
            spellCheck={false}
            autoFocus={!server}
            {...f.bind("server_url")}
          />
        </Field>
        <Field label="Email" required>
          <Input type="email" autoComplete="username" autoFocus={!!server} {...f.bind("email")} />
        </Field>
        <Field label="Password" required>
          <Input type="password" autoComplete="current-password" {...f.bind("password")} />
        </Field>
        <Button type="submit" variant="primary" pending={f.pending}>
          Sign in
        </Button>
        <p className="text-sm text-ink-3">The first sign-in needs the internet. After that you can work without it.</p>
      </form>
    </Page>
  );
}

export function StartProblem({ message, onRetry }: { message: string; onRetry: () => void }) {
  return (
    <Page title="BusinessOS cannot start">
      <Notice tone="bad">{message}</Notice>
      <Button className="mt-4" icon={RotateCw} onClick={onRetry}>
        Try again
      </Button>
    </Page>
  );
}
