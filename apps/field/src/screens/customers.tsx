import { inr, isNegative, isZero, stateLabel } from "@businessos/format";
import {
  Badge,
  Button,
  DataTable,
  EmptyState,
  ErrorState,
  Facts,
  Notice,
  PageHeader,
  PageSkeleton,
  Panel,
  SearchInput,
  Stat,
  StatBand,
} from "@businessos/ui";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { ClipboardList, IndianRupee, MapPin, UserPlus } from "lucide-react";
import { useState } from "react";
import { Link, useNavigate, useParams } from "react-router";
import { useCan } from "../lib/data";
import { CUSTOMER_TYPES, PARTY_STATUS, explain } from "../lib/labels";
import { native, type CustomerView } from "../lib/native";
import { Two, WALK_IN } from "./parts";
import { RecordList } from "./records";

const PAGE = 50;

const balance = (c: CustomerView) =>
  isNegative(c.estimated_outstanding) ? (
    <>
      {inr(c.estimated_outstanding.replace("-", ""))} <span className="text-sm font-[400] text-ink-3">advance</span>
    </>
  ) : (
    inr(c.estimated_outstanding)
  );
const credit = (c: CustomerView) => (c.credit_available === null ? "No limit" : inr(c.credit_available));

export function CustomersPage() {
  const can = useCan();
  const navigate = useNavigate();
  const [q, setQ] = useState("");
  const [limit, setLimit] = useState(PAGE);
  const found = useQuery({
    queryKey: ["customers", q, limit],
    queryFn: () => native.searchCustomers(q, limit),
    placeholderData: keepPreviousData,
  });
  return (
    <>
      <PageHeader
        title="Customers"
        actions={
          can("customers.write") && (
            <Button asChild>
              <Link to="/new/customer">
                <UserPlus aria-hidden className="size-4" /> New customer
              </Link>
            </Button>
          )
        }
      />
      <SearchInput
        label="Name, code or phone"
        value={q}
        onValueChange={(v) => {
          setQ(v);
          setLimit(PAGE);
        }}
        className="mb-4 max-w-md"
      />
      <DataTable
        label="Customers"
        rows={found.data?.filter((c) => c.code !== WALK_IN)}
        rowKey={(c) => c.id}
        pending={found.isPending}
        error={found.error && new Error(explain(found.error))}
        onRetry={() => void found.refetch()}
        onOpen={(c) => void navigate(`/customers/${c.id}`)}
        empty={
          <EmptyState title={q ? `Nobody matches “${q}”` : "No customers on this device yet"}>
            {q ? "Try part of the name, or the phone number." : "They appear after the first sync."}
          </EmptyState>
        }
        columns={[
          {
            id: "name",
            header: "Customer",
            cell: (c) => (
              <Two
                top={
                  <>
                    <Link to={`/customers/${c.id}`} className="font-[600] hover:underline">
                      {c.name}
                    </Link>{" "}
                    {c.status !== "approved" && <Badge tone="wait">{PARTY_STATUS[c.status]}</Badge>}{" "}
                    {c.is_local && <Badge>Not on the server yet</Badge>}
                  </>
                }
                sub={[c.code, c.phone].filter(Boolean).join(", ")}
              />
            ),
          },
          { id: "type", header: "Type", from: "md", cell: (c) => CUSTOMER_TYPES[c.customer_type] },
          { id: "balance", header: "Owes", align: "right", cell: balance },
          { id: "credit", header: "Credit left", align: "right", from: "sm", cell: credit },
        ]}
      />
      {found.data?.length === limit && limit < 500 && (
        <div className="mt-3 text-center">
          <Button onClick={() => setLimit(limit + PAGE)}>Show more</Button>
        </div>
      )}
    </>
  );
}

export function CustomerPage() {
  const { id = "" } = useParams();
  const can = useCan();
  const { data: c, error } = useQuery({ queryKey: ["customer", id], queryFn: () => native.customer(id) });
  if (error) return <ErrorState error={new Error(explain(error))} />;
  if (!c) return <PageSkeleton />;
  const actions = [
    ["/new/order", "Take order", ClipboardList, can("orders.create")],
    ["/new/visit", "Record visit", MapPin, can("visits.create")],
    ["/new/payment", "Collect payment", IndianRupee, can("payments.create")],
  ] as const;
  return (
    <>
      <PageHeader
        title={c.name}
        back={
          <Link to="/customers" className="text-brand-ink underline underline-offset-3">
            Customers
          </Link>
        }
        meta={
          <>
            {c.code} <span>{CUSTOMER_TYPES[c.customer_type]}</span>
            {c.status !== "approved" && <Badge tone="wait">{PARTY_STATUS[c.status]}</Badge>}
          </>
        }
      />
      <div className="mb-4 grid gap-2 sm:flex">
        {actions
          .filter(([, , , allowed]) => allowed)
          .map(([to, label, Icon], i) => (
            <Button key={to} asChild size="lg" variant={i === 0 ? "primary" : "secondary"}>
              <Link to={`${to}?customer=${c.id}`}>
                <Icon aria-hidden className="size-4" /> {label}
              </Link>
            </Button>
          ))}
      </div>
      {c.status !== "approved" && (
        <Notice tone="wait" className="mb-4">
          {c.status === "blocked"
            ? "The office has blocked this customer. New orders are not possible."
            : "You can take orders. The office has to approve the customer before they are delivered."}
        </Notice>
      )}
      <StatBand className="mb-5">
        <Stat label={isNegative(c.estimated_outstanding) ? "Paid in advance" : "Owes"} value={balance(c)} />
        <Stat label="Credit left" value={credit(c)} note={c.credit_limit != null && `Limit ${inr(c.credit_limit)}`} />
        {!isZero(c.pending_orders) && <Stat label="Orders waiting to send" value={inr(c.pending_orders)} />}
      </StatBand>
      <Panel title="Contact" className="mb-5">
        <Facts
          items={[
            ["Contact person", c.contact_person],
            ["Phone", c.phone && <a href={`tel:${c.phone.replace(/[^\d+]/g, "")}`}>{c.phone}</a>],
            ["Email", c.email],
            ["GSTIN", c.gstin],
            ["Drug licence", c.drug_license_no],
            ["State", stateLabel(c.state_code)],
            ["Address", c.billing_address],
          ]}
        />
      </Panel>
      <h2 className="title-type mb-2 text-lg">Made on this device</h2>
      <RecordList filter={{ customer_id: c.id, limit: 20 }} />
    </>
  );
}
