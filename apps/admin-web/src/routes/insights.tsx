import type { CustomerScore, DemandForecast, RepeatPurchase } from "@businessos/api-client";
import { formatDate, inr, percent, qty } from "@businessos/format";
import { Badge, EmptyState, Field, Notice, Select, Tabs, type Tone } from "@businessos/ui";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { useSearchParams } from "react-router";
import { api } from "../lib/api";
import { useListState } from "../lib/hooks";
import { CUSTOMER_TYPES } from "../lib/labels";
import { AppPage, Filters, PagedTable, TextLink, Two } from "../lib/list";
import { useCan } from "../lib/session-store";
import { MarketingNav } from "./marketing-nav";

type View = "customers" | "reorder" | "demand";

export function InsightsPage() {
  const can = useCan();
  const [url, setUrl] = useSearchParams();
  const tabs: [View, string][] = [
    ["customers", "Best and fading customers"],
    ["reorder", "Due to reorder"],
    ...(can("reports.read") ? ([["demand", "Demand forecast"]] as [View, string][]) : []),
  ];
  const view = tabs.find(([v]) => v === url.get("view"))?.[0] ?? "customers";
  return (
    <AppPage title="Insights">
      <MarketingNav />
      <Tabs label="Insights" tabs={tabs} value={view} onValueChange={(v) => setUrl({ view: v }, { replace: true })}>
        {view === "customers" ? <Customers /> : view === "reorder" ? <Reorder /> : <Demand />}
      </Tabs>
    </AppPage>
  );
}

function CustomerName({
  row,
}: {
  row: { party_id: string; name: string; customer_type: CustomerScore["customer_type"] };
}) {
  const can = useCan();
  return (
    <Two
      top={can("customers.read") ? <TextLink to={`/customers/${row.party_id}`}>{row.name}</TextLink> : row.name}
      sub={CUSTOMER_TYPES[row.customer_type]}
    />
  );
}

const GROUPS: Record<NonNullable<CustomerScore["group"]>, [string, Tone]> = {
  champion: ["Champion", "ok"],
  loyal: ["Loyal", "ok"],
  new: ["New", "info"],
  regular: ["Regular", "neutral"],
  at_risk: ["At risk", "wait"],
  lost: ["Lost", "bad"],
};

function Customers() {
  const list = useListState();
  return (
    <>
      <p className="mb-4 max-w-prose text-ink-2">
        Each customer is scored from 1 to 5 on how recently, how often and how much they buy, compared with your other
        customers.
      </p>
      <Filters list={list} search="Search customers" />
      <PagedTable
        name="insight-customers"
        label="Customer scores"
        list={list}
        fetch={(signal) => api.marketing.insights.customers(list.query, signal)}
        rowKey={(r) => r.party_id}
        empty={
          <EmptyState title="No purchases to analyse yet">Scores appear once customers have been invoiced.</EmptyState>
        }
        columns={[
          { id: "name", header: "Customer", cell: (r) => <CustomerName row={r} /> },
          {
            id: "group",
            header: "Group",
            cell: (r) =>
              r.group ? (
                <Badge tone={GROUPS[r.group][1]}>{GROUPS[r.group][0]}</Badge>
              ) : (
                <span className="text-sm text-ink-3">Needs 5 customers</span>
              ),
          },
          {
            id: "last",
            header: "Last purchase",
            from: "sm",
            cell: (r) => (
              <Two
                top={formatDate(r.last_purchase_date)}
                sub={r.recency_days === 0 ? "today" : `${qty(r.recency_days)} days ago`}
              />
            ),
          },
          { id: "times", header: "Purchases", align: "right", from: "md", cell: (r) => qty(r.frequency) },
          { id: "spent", header: "Spent", align: "right", cell: (r) => inr(r.monetary) },
          {
            id: "score",
            header: "Recent, often, much",
            align: "right",
            from: "lg",
            cell: (r) => r.r !== null && `${r.r}, ${r.f}, ${r.m}`,
          },
        ]}
      />
    </>
  );
}

function Reorder() {
  const list = useListState();
  const [ahead, setAhead] = useState("7");
  const query = { ...list.query, within_days: Number(ahead) };
  const key = `insight-reorder-${ahead}`;
  const fetch = (signal: AbortSignal) => api.marketing.insights.repeatPurchase(query, signal);
  // Same key as the table: one request serves both.
  const extra =
    useQuery({ queryKey: [key, list.query], queryFn: ({ signal }) => fetch(signal) }).data?.insufficient_data_count ??
    0;
  return (
    <>
      <p className="mb-4 max-w-prose text-ink-2">
        Customers whose usual time between purchases is up, from their own buying history.
      </p>
      <Filters list={list} search="Search customers">
        <Field label="Look ahead" hideLabel>
          <Select
            value={ahead}
            onChange={(e) => {
              setAhead(e.target.value);
              list.setPage(1);
            }}
            options={[
              ["0", "Due today or earlier"],
              ["7", "Due within 7 days"],
              ["30", "Due within 30 days"],
              ["90", "Due within 90 days"],
            ]}
          />
        </Field>
      </Filters>
      <PagedTable
        name={key}
        label="Customers due to reorder"
        list={list}
        fetch={fetch}
        rowKey={(r: RepeatPurchase) => r.party_id}
        empty={
          <EmptyState title="Nobody is due">
            {extra > 0
              ? `${qty(extra)} customers have too few purchases to judge.`
              : "A customer needs a few purchases before a rhythm shows."}
          </EmptyState>
        }
        columns={[
          { id: "name", header: "Customer", cell: (r) => <CustomerName row={r} /> },
          {
            id: "due",
            header: "Due",
            cell: (r) => (
              <Two
                top={formatDate(r.due_date)}
                sub={
                  r.overdue_days > 0 ? (
                    <span className="text-haldi-ink">{qty(r.overdue_days)} days late</span>
                  ) : r.overdue_days === 0 ? (
                    "today"
                  ) : (
                    `in ${qty(-r.overdue_days)} days`
                  )
                }
              />
            ),
          },
          {
            id: "usual",
            header: "Usually every",
            align: "right",
            from: "sm",
            cell: (r) => `${qty(r.median_interval_days)} days`,
          },
          { id: "last", header: "Last purchase", from: "md", cell: (r) => formatDate(r.last_purchase_date) },
          { id: "count", header: "Purchases", align: "right", from: "md", cell: (r) => qty(r.purchase_count) },
          {
            id: "lapsed",
            header: "Signal",
            from: "sm",
            cell: (r) => r.likely_lapsed && <Badge tone="bad">Probably lost</Badge>,
          },
        ]}
      />
      {extra > 0 && (
        <p className="mt-3 text-sm text-ink-3">{qty(extra)} more customers have too few purchases to judge.</p>
      )}
    </>
  );
}

const METHODS: Record<NonNullable<DemandForecast["method"]>, string> = {
  seasonal_naive: "Same weeks last year",
  moving_average: "Recent average",
  exponential_smoothing: "Weighted recent sales",
};

function Demand() {
  const list = useListState();
  const [days, setDays] = useState("30");
  return (
    <>
      <Notice className="mb-4">
        An estimate from past sales, tested against your own history. It does not know about offers, festivals or new
        products.
      </Notice>
      <Filters list={list} search="Search products">
        <Field label="Forecast for" hideLabel>
          <Select
            value={days}
            onChange={(e) => {
              setDays(e.target.value);
              list.setPage(1);
            }}
            options={["7", "15", "30", "60", "90"].map((d) => [d, `Next ${d} days`] as const)}
          />
        </Field>
      </Filters>
      <PagedTable
        name={`insight-demand-${days}`}
        label="Demand forecast"
        list={list}
        fetch={(signal) => api.marketing.insights.demandForecast({ ...list.query, days: Number(days) }, signal)}
        rowKey={(r: DemandForecast) => r.variant_id}
        empty={<EmptyState title="Nothing to forecast yet">Forecasts need a few weeks of sales.</EmptyState>}
        columns={[
          {
            id: "name",
            header: "Product",
            cell: (r) => (
              <Two top={r.variant_name ? `${r.product_name}, ${r.variant_name}` : r.product_name} sub={r.sku} />
            ),
          },
          {
            id: "forecast",
            header: "Expected demand",
            align: "right",
            cell: (r) =>
              r.forecast_quantity === null ? (
                <span className="text-sm text-ink-3">Not enough history</span>
              ) : (
                <span className="font-[600]">
                  {qty(r.forecast_quantity)} {r.unit}
                </span>
              ),
          },
          {
            id: "error",
            header: "Typical error",
            align: "right",
            from: "sm",
            cell: (r) => r.backtest_error_percent !== null && percent(r.backtest_error_percent),
          },
          {
            id: "method",
            header: "Method",
            from: "md",
            cell: (r) => <Two top={r.method && METHODS[r.method]} sub={r.reason} />,
          },
          {
            id: "history",
            header: "History",
            align: "right",
            from: "lg",
            cell: (r) => `${qty(r.history_weeks)} weeks`,
          },
        ]}
      />
    </>
  );
}
