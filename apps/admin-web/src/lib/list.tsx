import type { Page } from "@businessos/api-client";
import { formatDate, presetRange, RANGE_PRESETS, today, type Range, type RangePreset } from "@businessos/format";
import {
  Badge,
  Button,
  DataTable,
  EmptyState,
  Field,
  Input,
  PageHeader,
  SearchInput,
  Select,
  cn,
  type Column,
} from "@businessos/ui";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { useState, type ReactNode } from "react";
import { Link, NavLink } from "react-router";
import { PER_PAGE, useDocumentTitle, type ListState } from "./hooks";
import { tone } from "./labels";
import { useTimezone } from "./session-store";

export function AppPage({
  title,
  children,
  ...header
}: { title: string } & Omit<Parameters<typeof PageHeader>[0], "title"> & { children: ReactNode }) {
  useDocumentTitle(title);
  return (
    <>
      <PageHeader title={title} {...header} />
      {children}
    </>
  );
}

/** Links between the pages of one section; only those the user may open. */
export function SectionNav({
  label,
  items,
}: {
  label: string;
  items: readonly (readonly [to: string, text: string, show: boolean])[];
}) {
  const visible = items.filter(([, , show]) => show);
  if (visible.length < 2) return null;
  return (
    <nav aria-label={label} className="mb-5 flex gap-5 overflow-x-auto border-b border-line print:hidden">
      {visible.map(([to, text]) => (
        <NavLink
          key={to}
          to={to}
          end
          ref={(el) => {
            if (el?.getAttribute("aria-current")) el.scrollIntoView({ block: "nearest", inline: "nearest" });
          }}
          className={({ isActive }) =>
            cn(
              "-mb-px border-b-2 border-transparent py-2 whitespace-nowrap text-ink-2 hover:text-ink focus-visible:-outline-offset-2",
              isActive && "border-brand font-[600] text-ink",
            )
          }
        >
          {text}
        </NavLink>
      ))}
    </nav>
  );
}

export function Filters({
  list,
  search,
  children,
}: {
  list: Pick<ListState, "text" | "setText" | "filtered" | "clear">;
  search?: string;
  children?: ReactNode;
}) {
  return (
    <div className="mb-3 flex flex-wrap items-end gap-2 print:hidden">
      {search && (
        <SearchInput
          data-page-search
          value={list.text}
          onValueChange={list.setText}
          label={search}
          className="w-full sm:w-72"
        />
      )}
      {children}
      {list.filtered && (
        <Button variant="ghost" onClick={list.clear}>
          Clear filters
        </Button>
      )}
    </div>
  );
}

export function FilterSelect<K extends string>({
  list,
  name,
  label,
  all,
  options,
}: {
  list: { filters: Record<K, string>; setFilter: (k: K, v: string) => void };
  name: K;
  label: string;
  /** Text of the "no filter" choice. */
  all: string;
  options: readonly (readonly [string, string])[];
}) {
  return (
    <span className="min-w-36 flex-1 sm:flex-none">
      <Select
        aria-label={label}
        placeholder={all}
        options={options}
        value={list.filters[name]}
        onChange={(e) => list.setFilter(name, e.target.value)}
        className={cn(list.filters[name] && "border-brand font-[560]")}
      />
    </span>
  );
}

/** From and to dates as list filters; either may be open. */
export function DateFilter({
  list,
}: {
  list: { filters: Record<"from" | "to", string>; setFilter: (k: "from" | "to", v: string) => void };
}) {
  return (
    <span className="flex flex-1 items-center gap-1.5 sm:flex-none">
      {(["from", "to"] as const).map((k) => (
        <Input
          key={k}
          type="date"
          aria-label={k === "from" ? "From date" : "To date"}
          title={k === "from" ? "From date" : "To date"}
          value={list.filters[k]}
          onChange={(e) => list.setFilter(k, e.target.value)}
          className={cn("min-w-0 sm:w-38", list.filters[k] && "border-brand")}
        />
      ))}
    </span>
  );
}

export function PagedTable<T>({
  name,
  list,
  fetch,
  empty,
  ...table
}: {
  name: string;
  list: Pick<ListState, "query" | "page" | "setPage" | "filtered" | "clear">;
  fetch: (signal: AbortSignal) => Promise<Page<T>>;
  label: string;
  columns: readonly Column<T>[];
  rowKey: (row: T) => string;
  onOpen?: (row: T) => void;
  /** Shown when there is nothing at all, not when filters match nothing. */
  empty: ReactNode;
}) {
  const result = useQuery({
    queryKey: [name, list.query],
    queryFn: ({ signal }) => fetch(signal),
    placeholderData: keepPreviousData,
  });
  return (
    <DataTable
      {...table}
      rows={result.data?.items}
      pending={result.isPending}
      stale={result.isPlaceholderData}
      error={result.error}
      onRetry={() => void result.refetch()}
      empty={
        list.filtered ? (
          <EmptyState title="No matches" action={<Button onClick={list.clear}>Clear filters</Button>}>
            Nothing fits the search and filters above.
          </EmptyState>
        ) : (
          empty
        )
      }
      page={
        result.data && {
          page: list.page,
          perPage: result.data.per_page || PER_PAGE,
          total: result.data.total,
          onPageChange: list.setPage,
        }
      }
    />
  );
}

export const Status = <K extends string>({ value, labels }: { value: K; labels: Record<K, string> }) => (
  <Badge tone={tone(value)}>{labels[value] ?? value}</Badge>
);

export const TextLink = ({ to, children, className }: { to: string; children: ReactNode; className?: string }) => (
  <Link
    to={to}
    className={cn(
      "font-[560] text-brand-ink underline decoration-transparent underline-offset-3 hover:decoration-current",
      className,
    )}
  >
    {children}
  </Link>
);

export const BackLink = ({ to, children }: { to: string; children: ReactNode }) => (
  <Link to={to} className="text-ink-2 underline decoration-line-strong underline-offset-3 hover:text-ink">
    {children}
  </Link>
);

/** A document number that wraps only before its serial part: ORD/26-27/ 000006. */
export const DocNo = ({ no }: { no: string }) => {
  const cut = no.lastIndexOf("/") + 1;
  return (
    <>
      <span className="whitespace-nowrap">{no.slice(0, cut)}</span>
      <wbr />
      <span className="whitespace-nowrap">{no.slice(cut)}</span>
    </>
  );
};

/** Two lines in one cell: what it is, and the detail that tells similar rows apart. */
export const Two = ({ top, sub }: { top: ReactNode; sub?: ReactNode }) => (
  <>
    <span className="block">{top}</span>
    {sub && <span className="block text-sm text-ink-3">{sub}</span>}
  </>
);

export function useRange(initial: RangePreset = "30d") {
  const tz = useTimezone();
  const [choice, setChoice] = useState<RangePreset | "custom">(initial);
  const [custom, setCustom] = useState<Range>(() => presetRange(initial, today(tz)));
  const range = choice === "custom" ? custom : presetRange(choice, today(tz));
  return { choice, setChoice, custom, setCustom, range, valid: !!range.from && !!range.to && range.from <= range.to };
}

export function RangePicker({ state }: { state: ReturnType<typeof useRange> }) {
  const { choice, setChoice, range, setCustom, custom } = state;
  return (
    <div className="flex flex-wrap items-end gap-2">
      <Field label="Period" hideLabel>
        <Select
          value={choice}
          onChange={(e) => {
            const next = e.target.value as RangePreset | "custom";
            if (next === "custom") setCustom(range);
            setChoice(next);
          }}
          options={[...RANGE_PRESETS, ["custom", "Custom dates"]]}
        />
      </Field>
      {choice === "custom" ? (
        <>
          <Field label="From" hideLabel error={state.valid ? undefined : "Choose from before to"}>
            <Input
              type="date"
              value={custom.from}
              max={custom.to}
              onChange={(e) => setCustom({ ...custom, from: e.target.value })}
            />
          </Field>
          <Field label="To" hideLabel>
            <Input
              type="date"
              value={custom.to}
              min={custom.from}
              onChange={(e) => setCustom({ ...custom, to: e.target.value })}
            />
          </Field>
        </>
      ) : (
        <span className="num pb-1.5 text-sm text-ink-2">
          {formatDate(range.from)} to {formatDate(range.to)}
        </span>
      )}
    </div>
  );
}
