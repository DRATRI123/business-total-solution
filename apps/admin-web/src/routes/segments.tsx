import type { RuleField, Segment } from "@businessos/api-client";
import { STATES, formatTimestampDate, qty, stateLabel } from "@businessos/format";
import {
  Button,
  ConfirmDialog,
  DecimalInput,
  Dialog,
  DialogActions,
  EmptyState,
  Field,
  IconButton,
  Input,
  Menu,
  Notice,
  Panel,
  Select,
  toast,
} from "@businessos/ui";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { Pencil, Plus, Trash2, X } from "lucide-react";
import { useState } from "react";
import { api, errorMessage, refreshAll } from "../lib/api";
import { useDebounced, useListState } from "../lib/hooks";
import { CUSTOMER_TYPES, options } from "../lib/labels";
import { AppPage, Filters, PagedTable } from "../lib/list";
import { VariantPicker, treeOptions, useCategories, useTerritories } from "../lib/pickers";
import { RULE_FIELDS, blankRule, opsFor, ruleProblem, toDraft, toRules, type DraftRule } from "../lib/segments";
import { useCan, useTimezone } from "../lib/session-store";
import { MarketingNav } from "./marketing-nav";

export function SegmentsPage() {
  const can = useCan();
  const tz = useTimezone();
  const list = useListState();
  const [editing, setEditing] = useState<Segment | "new" | null>(null);
  const [deleting, setDeleting] = useState<Segment | null>(null);
  const manage = can("marketing.manage");
  const name = useValueNames();
  const newButton = manage && (
    <Button variant="primary" data-create onClick={() => setEditing("new")}>
      New segment
    </Button>
  );
  return (
    <AppPage title="Customer segments" actions={newButton}>
      <MarketingNav />
      <Filters list={list} search="Search segments" />
      <PagedTable
        name="segments"
        label="Segments"
        list={list}
        fetch={(signal) => api.marketing.segments.list(list.query, signal)}
        rowKey={(s) => s.id}
        onOpen={manage ? setEditing : undefined}
        empty={
          <EmptyState title="No segments yet">
            A segment is a group of customers that a campaign is sent to, chosen by rules such as state or last
            purchase.
          </EmptyState>
        }
        columns={[
          { id: "name", header: "Segment", cell: (s) => <span className="font-[560]">{s.name}</span> },
          {
            id: "rules",
            header: "Customers who",
            cell: (s) => <span className="text-ink-2">{describe(toDraft(s.rules), name)}</span>,
          },
          {
            id: "created",
            header: "Created",
            from: "md",
            className: "whitespace-nowrap",
            cell: (s) => formatTimestampDate(s.created_at, tz),
          },
          {
            id: "menu",
            header: <span className="sr-only">Actions</span>,
            align: "right",
            cell: (s) =>
              manage && (
                <span className="-my-1.5 inline-block">
                  <Menu
                    label={`Actions for ${s.name}`}
                    items={[
                      { label: "Edit", icon: Pencil, onSelect: () => setEditing(s) },
                      { label: "Delete", icon: Trash2, danger: true, onSelect: () => setDeleting(s) },
                    ]}
                  />
                </span>
              ),
          },
        ]}
      />
      <Dialog
        open={editing !== null}
        onOpenChange={(o) => !o && setEditing(null)}
        kind="sheet"
        size="lg"
        title={editing === "new" ? "New segment" : "Edit segment"}
      >
        {editing && <SegmentForm segment={editing === "new" ? undefined : editing} onDone={() => setEditing(null)} />}
      </Dialog>
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(o) => !o && setDeleting(null)}
        title={`Delete ${deleting?.name ?? "segment"}?`}
        description="Customers are not affected. A segment that a campaign uses cannot be deleted."
        confirmLabel="Delete segment"
        cancelLabel="Keep segment"
        danger
        describeError={errorMessage}
        onConfirm={async () => {
          await api.marketing.segments.remove(deleting!.id);
          toast.success("Segment deleted");
          refreshAll();
        }}
      />
    </AppPage>
  );
}

/** Names behind the ids that rules hold. */
function useValueNames() {
  const can = useCan();
  const territories = useTerritories();
  const categories = useCategories();
  const catalog = useQuery({
    queryKey: ["catalog-names"],
    enabled: can("products.read"),
    queryFn: ({ signal }) => api.catalog({ per_page: 200 }, signal),
    staleTime: 300_000,
  });
  const [picked, setPicked] = useState<Record<string, string>>({});
  return {
    remember: (id: string, text: string) => setPicked((p) => ({ ...p, [id]: text })),
    of: (field: RuleField, value: string): string => {
      switch (field) {
        case "customer_type":
          return CUSTOMER_TYPES[value as keyof typeof CUSTOMER_TYPES] ?? value;
        case "state_code":
          return stateLabel(value);
        case "territory_id":
          return territories.data?.find((t) => t.id === value)?.name ?? "a territory";
        case "bought_category_id":
          return categories.data?.find((c) => c.id === value)?.name ?? "a category";
        case "bought_variant_id":
          return picked[value] ?? catalog.data?.items.find((v) => v.variant_id === value)?.name ?? "a product";
        default:
          return value;
      }
    },
  };
}
type Names = ReturnType<typeof useValueNames>;

const describe = (rules: DraftRule[], names: Names) =>
  rules.length === 0
    ? "All approved customers"
    : rules
        .map((r) => {
          const text = r.values.map((v) => names.of(r.field, v)).join(" or ");
          const op = opsFor(r.field).find(([o]) => o === r.op)?.[1] ?? "";
          return r.op === "in"
            ? `${RULE_FIELDS[r.field].label}: ${text}`
            : `${RULE_FIELDS[r.field].label} ${op} ${text}`;
        })
        .join(", and ");

function SegmentForm({ segment, onDone }: { segment?: Segment; onDone: () => void }) {
  const names = useValueNames();
  const [name, setName] = useState(segment?.name ?? "");
  const [rules, setRules] = useState<DraftRule[]>(() =>
    segment ? toDraft(segment.rules) : [blankRule("customer_type")],
  );
  const [tried, setTried] = useState(false);
  const [pending, setPending] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const problems = rules.map(ruleProblem);
  const valid = problems.every((p) => !p);
  const patch = (i: number, p: Partial<DraftRule>) =>
    setRules((rs) => rs.map((r, j) => (j === i ? { ...r, ...p } : r)));

  const save = async () => {
    setTried(true);
    if (!name.trim() || !valid || pending) return;
    setPending(true);
    setProblem(null);
    const body = { name: name.trim(), rules: toRules(rules) };
    try {
      await (segment ? api.marketing.segments.update(segment.id, body) : api.marketing.segments.create(body));
      toast.success(segment ? "Segment saved" : "Segment created");
      refreshAll();
      onDone();
    } catch (e) {
      setProblem(errorMessage(e));
    } finally {
      setPending(false);
    }
  };

  return (
    <form
      noValidate
      className="flex flex-1 flex-col gap-5"
      onSubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      {problem && <Notice tone="bad">{problem}</Notice>}
      <Field label="Name" required error={tried && !name.trim() ? "Required" : undefined}>
        <Input
          autoFocus
          value={name}
          maxLength={200}
          onChange={(e) => setName(e.target.value)}
          placeholder="Distributors in Gujarat, quiet for 60 days"
        />
      </Field>
      <fieldset>
        <legend className="mb-2 font-[620]">
          {rules.length > 1 ? "Customers who match all of these" : "Customers who match"}
        </legend>
        <ul className="flex flex-col gap-3">
          {rules.map((r, i) => (
            <li
              key={i}
              className="grid grid-cols-[minmax(0,1fr)_auto] items-start gap-2 rounded-md bg-sunken p-3 sm:grid-cols-[13rem_7.5rem_minmax(0,1fr)_auto]"
            >
              <Select
                aria-label={`Rule ${i + 1}`}
                value={r.field}
                options={Object.entries(RULE_FIELDS).map(([k, f]) => [k, f.label] as const)}
                onChange={(e) => patch(i, blankRule(e.target.value as RuleField))}
              />
              <IconButton
                label={`Remove rule ${i + 1}`}
                icon={Trash2}
                className="sm:order-last"
                onClick={() => setRules((rs) => rs.filter((_, j) => j !== i))}
              />
              <Select
                aria-label="Comparison"
                value={r.op}
                options={opsFor(r.field)}
                onChange={(e) => {
                  const op = e.target.value as DraftRule["op"];
                  patch(i, { op, values: op === "in" ? r.values : r.values.slice(0, 1) });
                }}
                className="max-sm:col-span-2"
              />
              <div className="max-sm:col-span-2">
                <RuleValue rule={r} names={names} onChange={(values) => patch(i, { values })} />
                {tried && problems[i] && <p className="mt-1 text-xs font-[560] text-bad-ink">{problems[i]}</p>}
                {r.field === "last_purchase_days" && (
                  <p className="mt-1 text-xs text-ink-2">Customers who never bought are left out.</p>
                )}
              </div>
            </li>
          ))}
        </ul>
        {rules.length === 0 && <p className="text-ink-2">No rules: every approved customer is in this segment.</p>}
        <Button
          size="sm"
          icon={Plus}
          className="mt-3"
          disabled={rules.length >= 20}
          onClick={() => setRules((rs) => [...rs, blankRule("last_purchase_days")])}
        >
          Add rule
        </Button>
      </fieldset>
      <PreviewPanel rules={valid ? rules : null} />
      <DialogActions>
        <Button type="submit" variant="primary" pending={pending}>
          {segment ? "Save segment" : "Create segment"}
        </Button>
      </DialogActions>
    </form>
  );
}

function RuleValue({ rule, names, onChange }: { rule: DraftRule; names: Names; onChange: (values: string[]) => void }) {
  const territories = useTerritories();
  const categories = useCategories();
  const { field, op, values } = rule;
  const { kind, label } = RULE_FIELDS[field];
  if (kind !== "set") {
    return (
      <DecimalInput
        aria-label={label}
        prefix={kind === "money" ? "₹" : undefined}
        value={values[0] ?? ""}
        onChange={(e) => onChange([e.target.value])}
      />
    );
  }
  const multi = op === "in";
  const put = (v: string) => v && !values.includes(v) && onChange(multi ? [...values, v] : [v]);
  const choices: Partial<Record<RuleField, readonly (readonly [string, string])[]>> = {
    customer_type: options(CUSTOMER_TYPES),
    state_code: STATES.map(([code]) => [code, stateLabel(code)] as const),
    territory_id: treeOptions(territories.data),
    bought_category_id: treeOptions(categories.data),
  };
  return (
    <div className="flex flex-col gap-2">
      {field === "bought_variant_id" ? (
        <VariantPicker
          label={!multi && values[0] ? names.of(field, values[0]) : null}
          placeholder={values.length && multi ? "Add another product" : "Choose a product"}
          onPick={(v) => {
            names.remember(v.variant_id, v.name);
            put(v.variant_id);
          }}
        />
      ) : (
        <Select
          aria-label={label}
          value={multi ? "" : (values[0] ?? "")}
          placeholder={multi && values.length ? "Add another" : "Choose"}
          options={(choices[field] ?? []).filter(([v]) => !multi || !values.includes(v))}
          onChange={(e) => put(e.target.value)}
        />
      )}
      {multi && values.length > 0 && (
        <ul className="flex flex-wrap gap-1.5">
          {values.map((v) => (
            <li key={v} className="flex items-center rounded-sm bg-brand-soft pl-2 text-sm text-brand-ink">
              {names.of(field, v)}
              <button
                type="button"
                aria-label={`Remove ${names.of(field, v)}`}
                className="ml-0.5 flex size-6 items-center justify-center rounded-sm hover:bg-surface"
                onClick={() => onChange(values.filter((x) => x !== v))}
              >
                <X aria-hidden className="size-3.5" />
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function PreviewPanel({ rules }: { rules: DraftRule[] | null }) {
  const body = useDebounced(rules && JSON.stringify(toRules(rules)), 400);
  const preview = useQuery({
    queryKey: ["segment-preview", body],
    enabled: body !== null,
    queryFn: () => api.marketing.segments.preview({ rules: JSON.parse(body!) as ReturnType<typeof toRules> }),
    placeholderData: keepPreviousData,
  });
  const p = body === null ? undefined : preview.data;
  return (
    <Panel className="bg-canvas">
      <div aria-live="polite">
        {preview.error && body !== null ? (
          <p className="text-bad-ink">{errorMessage(preview.error)}</p>
        ) : !p ? (
          <p className="text-ink-2">
            {body === null ? "Complete the rules to see who matches." : "Counting customers"}
          </p>
        ) : (
          <>
            <p>
              <span className="figure-type text-2xl">{qty(p.total)}</span>{" "}
              {p.total === 1 ? "customer matches" : "customers match"}
            </p>
            <p className="mt-0.5 text-ink-2">
              {qty(p.reachable)} can be reached: they agreed to messages and have an address on at least one channel.
            </p>
            {p.sample.length > 0 && (
              <p className="mt-2 text-sm text-ink-3">
                {p.sample.map((s) => s.name).join(", ")}
                {p.total > p.sample.length && ` and ${qty(p.total - p.sample.length)} more`}
              </p>
            )}
          </>
        )}
      </div>
    </Panel>
  );
}
