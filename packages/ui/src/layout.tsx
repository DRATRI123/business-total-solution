import type { ReactNode } from "react";
import { cn } from "./cn";

export function PageHeader({
  title,
  meta,
  back,
  actions,
}: {
  title: ReactNode;
  meta?: ReactNode;
  back?: ReactNode;
  actions?: ReactNode;
}) {
  return (
    <header className="mb-5 flex flex-wrap items-end justify-between gap-x-6 gap-y-3 print:hidden">
      <div className="min-w-0">
        {back && <div className="mb-1 text-sm">{back}</div>}
        <h1 className="title-type text-2xl break-words">{title}</h1>
        {meta && <div className="mt-1.5 flex flex-wrap items-center gap-x-3 gap-y-1 text-ink-2">{meta}</div>}
      </div>
      {actions && <div className="flex flex-wrap items-center gap-2">{actions}</div>}
    </header>
  );
}

export function Panel({
  title,
  actions,
  children,
  className,
  flush,
}: {
  title?: ReactNode;
  actions?: ReactNode;
  children: ReactNode;
  className?: string;
  /** No inner padding, for tables. */
  flush?: boolean;
}) {
  return (
    <section className={cn("min-w-0 rounded-lg border border-line bg-surface", className)}>
      {(title || actions) && (
        <div className="flex min-h-12 flex-wrap items-center justify-between gap-2 px-4 pt-3 pb-1 sm:px-5">
          {title && <h2 className="title-type text-lg">{title}</h2>}
          {actions}
        </div>
      )}
      <div className={flush ? "" : "px-4 py-4 sm:px-5"}>{children}</div>
    </section>
  );
}

/** Label and value pairs. Empty values are left out. */
export function Facts({
  items,
  className,
}: {
  items: readonly (readonly [label: string, value: ReactNode] | false | null | undefined)[];
  className?: string;
}) {
  return (
    <dl className={cn("grid grid-cols-[repeat(auto-fill,minmax(11rem,1fr))] gap-x-6 gap-y-3.5", className)}>
      {items.map((item) => {
        if (!item || item[1] === null || item[1] === undefined || item[1] === "" || item[1] === false) return null;
        return (
          <div key={item[0]} className="min-w-0">
            <dt className="text-sm text-ink-3">{item[0]}</dt>
            <dd className="break-words whitespace-pre-line">{item[1]}</dd>
          </div>
        );
      })}
    </dl>
  );
}

/** A row of figures in one ruled band, not a grid of cards. */
export function StatBand({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <dl
      className={cn(
        "grid grid-cols-2 gap-px overflow-hidden rounded-lg border border-line bg-line lg:grid-flow-col lg:auto-cols-fr lg:grid-cols-none",
        "max-lg:[&>:last-child:nth-child(odd)]:col-span-2",
        className,
      )}
    >
      {children}
    </dl>
  );
}

export function Stat({ label, value, note }: { label: string; value: ReactNode; note?: ReactNode }) {
  return (
    <div className="min-w-0 bg-surface px-4 py-3.5 sm:px-5">
      <dt className="text-sm text-ink-2">{label}</dt>
      <dd className="figure-type mt-0.5 text-xl">{value}</dd>
      {note && <dd className="mt-0.5 text-sm text-ink-3">{note}</dd>}
    </div>
  );
}

export function Kbd({ children }: { children: ReactNode }) {
  return (
    <kbd className="inline-flex min-w-5 items-center justify-center rounded-sm border border-line-strong/50 bg-surface px-1 font-sans text-xs leading-5 text-ink-2">
      {children}
    </kbd>
  );
}
