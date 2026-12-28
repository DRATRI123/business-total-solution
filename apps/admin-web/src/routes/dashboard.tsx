import type { DashboardSummary } from "@businessos/api-client";
import { change, formatDate, inr, isZero, percent, qty } from "@businessos/format";
import { EmptyState, ErrorState, PageSkeleton, Panel, Stat, StatBand, cn } from "@businessos/ui";
import { DayColumns, RankBars } from "@businessos/ui/charts";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { ChevronRight } from "lucide-react";
import { Link } from "react-router";
import { api } from "../lib/api";
import { CHANNELS } from "../lib/labels";
import { AppPage, RangePicker, TextLink, useRange } from "../lib/list";
import { useCan } from "../lib/session-store";

export function DashboardPage() {
  const state = useRange("30d");
  const { range, valid } = state;
  const result = useQuery({
    queryKey: ["dashboard", range],
    enabled: valid,
    queryFn: ({ signal }) => api.reports.dashboard(range, signal),
    placeholderData: keepPreviousData,
  });
  const d = result.data;
  return (
    <AppPage title="Dashboard" actions={<RangePicker state={state} />}>
      {d ? (
        <div
          className={cn("transition-opacity", result.isPlaceholderData && "opacity-60")}
          aria-busy={result.isPlaceholderData}
        >
          <Summary d={d} />
        </div>
      ) : result.error ? (
        <ErrorState error={result.error} onRetry={() => void result.refetch()} />
      ) : (
        <PageSkeleton />
      )}
    </AppPage>
  );
}

function Summary({ d }: { d: DashboardSummary }) {
  const can = useCan();
  const diff = change(d.net_sales, d.previous_net_sales);
  return (
    <div className="flex flex-col gap-5">
      <div className="grid gap-5 lg:grid-cols-[minmax(0,1fr)_20rem]">
        <Panel>
          <p className="text-ink-2">Net sales before GST</p>
          <p className="figure-type mt-0.5 text-3xl">{inr(d.net_sales)}</p>
          {d.invoice_count === 0 ? (
            <EmptyState title="No sales in this period">
              Invoices and counter bills show up here, day by day.
            </EmptyState>
          ) : (
            <>
              <p className="mt-1 mb-4 text-sm text-ink-2">
                {qty(d.invoice_count)} {d.invoice_count === 1 ? "invoice" : "invoices"}.{" "}
                {diff ? (
                  <>
                    <span className={cn("font-[600]", diff.lt(0) ? "text-bad-ink" : "text-ok-ink")}>
                      {percent(diff.abs())} {diff.lt(0) ? "less" : "more"}
                    </span>{" "}
                    than the {inr(d.previous_net_sales)} of the period before.
                  </>
                ) : (
                  "There were no sales in the period before."
                )}
              </p>
              <DayColumns
                label="Net sales"
                points={d.sales_by_day.map((p) => ({ date: p.date, value: p.net_sales }))}
              />
            </>
          )}
        </Panel>
        <Attention d={d} />
      </div>
      <StatBand>
        <Stat
          label="Customers owe you"
          value={inr(d.receivables)}
          note={can("reports.read") && <TextLink to="/reports/aging">See by age</TextLink>}
        />
        <Stat label="Of that, overdue" value={inr(d.overdue_receivables)} />
        <Stat label="You owe suppliers" value={inr(d.payables)} />
        <Stat label="Collected" value={inr(d.collections)} note={`${formatDate(d.from)} to ${formatDate(d.to)}`} />
      </StatBand>
      <div className="grid items-start gap-5 lg:grid-cols-2">
        <Panel title="Sales by channel">
          {d.sales_by_channel.length === 0 ? (
            <EmptyState title="No sales in this period" />
          ) : (
            <RankBars
              rows={d.sales_by_channel.map((c) => ({
                key: c.channel,
                label: CHANNELS[c.channel],
                value: c.net_sales,
                display: inr(c.net_sales),
                note: `${qty(c.invoice_count)} ${c.invoice_count === 1 ? "invoice" : "invoices"}`,
              }))}
            />
          )}
        </Panel>
        <Panel title="Best selling products">
          {d.top_products.length === 0 ? (
            <EmptyState title="No sales in this period" />
          ) : (
            <RankBars
              rows={d.top_products.map((p) => ({
                key: p.variant_id,
                label: p.name,
                value: p.net_sales,
                display: inr(p.net_sales),
                note: [`${qty(p.quantity)} sold`, can("purchases.read") && `${inr(p.gross_profit)} gross profit`]
                  .filter(Boolean)
                  .join(", "),
              }))}
            />
          )}
        </Panel>
      </div>
    </div>
  );
}

function Attention({ d }: { d: DashboardSummary }) {
  const can = useCan();
  const items = [
    can("orders.read") &&
      d.orders_pending_approval > 0 && {
        to: "/orders?status=pending_approval",
        value: qty(d.orders_pending_approval),
        text: d.orders_pending_approval === 1 ? "order waits for approval" : "orders wait for approval",
      },
    can("invoices.read") &&
      !isZero(d.overdue_receivables) && {
        to: "/invoices?payment_status=overdue",
        value: inr(d.overdue_receivables),
        text: "is overdue from customers",
      },
    can("inventory.read") &&
      d.low_stock_count > 0 && {
        to: "/stock?low=true",
        value: qty(d.low_stock_count),
        text: d.low_stock_count === 1 ? "product is running low" : "products are running low",
      },
    can("inventory.read") &&
      d.expiring_batch_count > 0 && {
        to: "/stock?expiring_days=90",
        value: qty(d.expiring_batch_count),
        text: d.expiring_batch_count === 1 ? "batch expires within 90 days" : "batches expire within 90 days",
      },
  ].filter((i) => !!i);
  return (
    <Panel title="Needs attention" flush>
      {items.length === 0 ? (
        <p className="px-5 pt-1 pb-5 text-ink-2">
          Nothing is waiting. Approvals, overdue invoices, low stock and expiring batches appear here.
        </p>
      ) : (
        <ul className="pb-2">
          {items.map((i) => (
            <li key={i.to} className="border-t border-line first:border-t-0">
              <Link
                to={i.to}
                className="flex items-center gap-3 px-5 py-3 hover:bg-sunken focus-visible:-outline-offset-2"
              >
                <span aria-hidden className="h-9 w-1 rounded-full bg-haldi" />
                <span className="min-w-0 flex-1">
                  <span className="figure-type block text-lg">{i.value}</span>
                  <span className="text-ink-2">{i.text}</span>
                </span>
                <ChevronRight aria-hidden className="size-4 text-ink-3" />
              </Link>
            </li>
          ))}
        </ul>
      )}
    </Panel>
  );
}
