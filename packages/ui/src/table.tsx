import { ChevronLeft, ChevronRight } from "lucide-react";
import { useRef, type KeyboardEvent, type ReactNode } from "react";
import { IconButton } from "./button";
import { cn } from "./cn";
import { ErrorState, Skeleton } from "./feedback";

export interface Column<T> {
  id: string;
  header: ReactNode;
  cell: (row: T, index: number) => ReactNode;
  align?: "right";
  /** Smallest screen that shows this column; without it the column is always shown. */
  from?: "sm" | "md" | "lg" | "xl";
  className?: string;
  footer?: ReactNode;
}

const FROM = {
  sm: "hidden sm:table-cell",
  md: "hidden md:table-cell",
  lg: "hidden lg:table-cell",
  xl: "hidden xl:table-cell",
};

export interface TablePage {
  page: number;
  perPage: number;
  total: number;
  onPageChange: (page: number) => void;
}

export interface DataTableProps<T> {
  /** Names the table for screen readers. */
  label: string;
  columns: readonly Column<T>[];
  rows: readonly T[] | undefined;
  rowKey: (row: T, index: number) => string;
  /** Row click and Enter. Put a real link in the first column too. */
  onOpen?: (row: T) => void;
  pending?: boolean;
  /** Old rows are shown while new ones load. */
  stale?: boolean;
  error?: unknown;
  onRetry?: () => void;
  empty?: ReactNode;
  page?: TablePage;
  /** For tables inside a Panel. */
  bare?: boolean;
}

export function DataTable<T>(props: DataTableProps<T>) {
  const { columns, rows, onOpen, page } = props;
  const body = useRef<HTMLTableSectionElement>(null);

  const move = (e: KeyboardEvent<HTMLTableRowElement>, row: T) => {
    if (e.target !== e.currentTarget) return;
    const all = [...(body.current?.querySelectorAll<HTMLTableRowElement>("tr[tabindex]") ?? [])];
    const at = all.indexOf(e.currentTarget);
    const next = { ArrowDown: at + 1, ArrowUp: at - 1, Home: 0, End: all.length - 1 }[e.key];
    if (next !== undefined) {
      e.preventDefault();
      all[Math.max(0, Math.min(next, all.length - 1))]?.focus();
    } else if (e.key === "Enter") onOpen?.(row);
  };

  const hasFooter = columns.some((c) => c.footer !== undefined) && !!rows?.length;
  const cellClass = (c: Column<T>) => cn(c.align === "right" && "num text-right", c.from && FROM[c.from], c.className);

  return (
    <div className={cn("min-w-0", !props.bare && "overflow-hidden rounded-lg border border-line bg-surface")}>
      {props.error && !rows ? (
        <ErrorState error={props.error} onRetry={props.onRetry} />
      ) : (
        <>
          {!!props.error && (
            <p role="alert" className="bg-bad-soft px-5 py-2 text-sm text-bad-ink">
              These rows may be out of date. {props.error instanceof Error && props.error.message}
            </p>
          )}
          <div className="overflow-x-auto" aria-busy={props.pending || props.stale || undefined}>
            <table className={cn("w-full border-collapse text-left", props.stale && "opacity-60 transition-opacity")}>
              <caption className="sr-only">{props.label}</caption>
              <thead>
                <tr className="border-b border-line text-sm text-ink-2">
                  {columns.map((c) => (
                    <th
                      key={c.id}
                      scope="col"
                      className={cn(
                        "head-type px-2 py-2.5 sm:px-3 whitespace-nowrap first:pl-4 last:pr-4 sm:first:pl-5 sm:last:pr-5",
                        cellClass(c),
                      )}
                    >
                      {c.header}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody ref={body}>
                {props.pending &&
                  !rows &&
                  Array.from({ length: 6 }, (_, i) => (
                    <tr key={i} className="border-b border-line last:border-0">
                      {columns.map((c, j) => (
                        <td key={c.id} className={cn("px-2 py-3 sm:px-3 first:pl-5", cellClass(c))}>
                          <Skeleton className={cn(j === 0 ? "w-40" : "w-20", c.align === "right" && "ml-auto")} />
                        </td>
                      ))}
                    </tr>
                  ))}
                {rows?.map((row, i) => (
                  <tr
                    key={props.rowKey(row, i)}
                    tabIndex={onOpen ? (i === 0 ? 0 : -1) : undefined}
                    onKeyDown={onOpen && ((e) => move(e, row))}
                    onClick={
                      onOpen &&
                      ((e) => {
                        const target = e.target as Element;
                        // Clicks in a menu or dialog bubble here through React although they are elsewhere on the page.
                        const own = e.currentTarget.contains(target) && !target.closest("a,button,input,select,label");
                        if (own && !window.getSelection()?.toString()) onOpen(row);
                      })
                    }
                    className={cn(
                      "border-b border-line last:border-0",
                      onOpen &&
                        "cursor-pointer hover:bg-canvas focus-visible:bg-brand-soft focus-visible:-outline-offset-2",
                    )}
                  >
                    {columns.map((c) => (
                      <td
                        key={c.id}
                        className={cn(
                          "px-2 py-2.5 sm:px-3 align-top first:pl-4 last:pr-4 sm:first:pl-5 sm:last:pr-5",
                          cellClass(c),
                        )}
                      >
                        {c.cell(row, i)}
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
              {hasFooter && (
                <tfoot>
                  <tr className="border-t border-line-strong font-[620]">
                    {columns.map((c) => (
                      <td
                        key={c.id}
                        className={cn(
                          "px-2 py-2.5 sm:px-3 first:pl-4 last:pr-4 sm:first:pl-5 sm:last:pr-5",
                          cellClass(c),
                        )}
                      >
                        {c.footer}
                      </td>
                    ))}
                  </tr>
                </tfoot>
              )}
            </table>
            {props.pending && !rows && (
              <span role="status" className="sr-only">
                Loading
              </span>
            )}
          </div>
          {rows?.length === 0 &&
            (props.empty ?? <p className="px-5 py-10 text-center text-ink-2">Nothing here yet.</p>)}
          {page && page.total > 0 && <Pagination {...page} />}
        </>
      )}
    </div>
  );
}

export function Pagination({ page, perPage, total, onPageChange }: TablePage) {
  const pages = Math.max(1, Math.ceil(total / perPage));
  const first = (page - 1) * perPage + 1;
  return (
    <nav
      aria-label="Pages"
      className="flex items-center justify-between gap-3 border-t border-line px-4 py-1.5 text-sm text-ink-2 sm:px-5"
    >
      <p className="num" aria-live="polite">
        {first > total
          ? `Page ${page} is past the end of ${total}`
          : `${first} to ${Math.min(page * perPage, total)} of ${total}`}
      </p>
      <div className="flex items-center gap-1">
        <IconButton
          label="Previous page"
          icon={ChevronLeft}
          disabled={page <= 1}
          onClick={() => onPageChange(Math.min(page - 1, pages))}
        />
        <IconButton
          label="Next page"
          icon={ChevronRight}
          disabled={page >= pages}
          onClick={() => onPageChange(page + 1)}
        />
      </div>
    </nav>
  );
}
