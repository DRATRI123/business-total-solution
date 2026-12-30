import { inr, isZero } from "@businessos/format";
import {
  Button,
  ConfirmDialog,
  EmptyState,
  Field,
  Input,
  Kbd,
  Notice,
  PageHeader,
  Panel,
  Select,
} from "@businessos/ui";
import { useQuery } from "@tanstack/react-query";
import { useEffect, useEffectEvent, useRef, useState } from "react";
import { refresh, useSaleQuote, useSession } from "../lib/data";
import { Problem, blank, useForm } from "../lib/form";
import { explain, sentence, tenderProblem } from "../lib/labels";
import { native, type FinishedSale } from "../lib/native";
import {
  CustomerPicker,
  LinesTable,
  Scanner,
  Tenders,
  TotalsBlock,
  addItem,
  blankEntry,
  toItems,
  toTenders,
  type Entry,
  type Line,
  type Party,
} from "./parts";
import { PrintButton, Receipt } from "./receipt";

interface Cart {
  /** Id of the sale; it stays with the bill, so the bill can never be made twice. */
  id: string;
  customer: Party | null;
  lines: Line[];
  entries: Entry[];
}
const newCart = (): Cart => ({ id: crypto.randomUUID(), customer: null, lines: [], entries: [blankEntry()] });
/** The open bill survives a look at another screen. In memory only: customer names do not belong in web storage. */
const parked = new Map<string, Cart>();

export function SalePage() {
  const { device, me } = useSession();
  const [done, setDone] = useState<FinishedSale | null>(null);
  const [changing, setChanging] = useState(false);
  const [cart, setCart] = useState(() => parked.get(me.user.id) ?? newCart());
  useEffect(() => void parked.set(me.user.id, cart), [me.user.id, cart]);
  if (done) return <Finished sale={done} onNext={() => setDone(null)} />;
  if (!device || changing) return <TillSetup onDone={() => setChanging(false)} />;
  return (
    <>
      <PageHeader title="Counter sale" meta={`Till ${device.code}, ${device.name}`} />
      {!device.is_active && (
        <Notice
          tone="bad"
          className="mb-4"
          action={
            <Button size="sm" onClick={() => setChanging(true)}>
              Set up another till
            </Button>
          }
        >
          This till has been switched off by the office and cannot make bills.
        </Notice>
      )}
      <Counter
        cart={cart}
        setCart={setCart}
        onSold={(sale) => {
          setCart(newCart());
          setDone(sale);
          refresh();
        }}
      />
    </>
  );
}

function Finished({ sale: { record, settlement, receipt }, onNext }: { sale: FinishedSale; onNext: () => void }) {
  return (
    <div className="grid items-start gap-8 lg:grid-cols-[minmax(0,1fr)_auto] print:block">
      <div className="print:hidden" role="status">
        <h1 className="text-ink-2">
          Bill <strong>{receipt.bill_no}</strong> for {inr(receipt.totals.grand_total)} is saved.
        </h1>
        <p className="mt-6 text-lg text-ink-2">{isZero(settlement.change) ? "No change to give" : "Give change"}</p>
        <p className="figure-type text-3xl">{inr(settlement.change)}</p>
        {!isZero(receipt.balance_due) && (
          <Notice tone="wait" className="mt-4 max-w-md">
            {inr(receipt.balance_due)} is on {receipt.customer}'s account.
          </Notice>
        )}
        {record.warnings.length > 0 && (
          <Notice tone="wait" title="The bill is valid. Tell the office:" className="mt-4 max-w-md">
            {record.warnings.map((w) => (
              <p key={w}>{sentence(w)}</p>
            ))}
          </Notice>
        )}
        <div className="mt-6 flex flex-wrap gap-2">
          <Button autoFocus variant="primary" size="lg" onClick={onNext}>
            Next customer
          </Button>
          <PrintButton />
        </div>
      </div>
      <Receipt receipt={receipt} />
    </div>
  );
}

function Counter({
  cart,
  setCart,
  onSold,
}: {
  cart: Cart;
  setCart: React.Dispatch<React.SetStateAction<Cart>>;
  onSold: (sale: FinishedSale) => void;
}) {
  const { lines, entries, customer } = cart;
  const [error, setError] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  const [clearing, setClearing] = useState(false);
  const [tried, setTried] = useState(false);
  const scanRef = useRef<HTMLInputElement>(null);
  const customerRef = useRef<HTMLButtonElement>(null);
  const payRef = useRef<HTMLInputElement>(null);

  const items = toItems(lines);
  const {
    quote,
    current,
    error: quoteError,
  } = useSaleQuote(items && { customer_id: customer?.id ?? null, items, tenders: toTenders(entries) });
  const settlement = quote?.settlement ?? null;
  const problem = settlement && tenderProblem(settlement);

  const change = (next: Partial<Cart>) => {
    setError(null);
    setCart((c) => ({ ...c, ...next }));
  };

  const sell = async () => {
    setTried(true);
    if (!items || !quote || !current || problem || pending) return;
    setPending(true);
    setError(null);
    try {
      const sale = await native.completeSale({
        id: cart.id,
        customer_id: customer?.id ?? null,
        items,
        tenders: toTenders(entries),
        expected_total: quote.totals.grand_total,
      });
      setTried(false);
      onSold(sale);
    } catch (e) {
      setError(explain(e));
      refresh();
    } finally {
      setPending(false);
    }
  };

  const onKey = useEffectEvent((e: KeyboardEvent) => {
    if (document.querySelector("[role=dialog],[role=alertdialog]")) return;
    const run = {
      F2: () => scanRef.current?.focus(),
      F4: () => customerRef.current?.click(),
      F8: () => payRef.current?.focus(),
      F9: () => void sell(),
    }[e.key];
    if (!run) return;
    e.preventDefault();
    run();
  });
  useEffect(() => {
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  return (
    <div className="grid items-start gap-5 lg:grid-cols-[minmax(0,1fr)_23rem]">
      <div className="flex min-w-0 flex-col gap-4">
        <Scanner
          inputRef={scanRef}
          onAdd={(hit) => {
            setError(null);
            setCart((c) => ({ ...c, lines: addItem(c.lines, hit) }));
          }}
        />
        <LinesTable
          lines={lines}
          quoted={quote?.lines}
          short={quote?.short ?? []}
          current={current}
          onChange={(l) => change({ lines: l })}
          scanRef={scanRef}
          empty={
            <EmptyState title="Ready for the next customer">
              Scan a barcode, or type a product name and press Enter.
            </EmptyState>
          }
        />
        {current && !!quote?.short.length && (
          <Notice tone="wait">
            There is less in stock than on this bill. You can still sell what is in front of you; the office will see
            the difference.
          </Notice>
        )}
        <p className="hidden flex-wrap gap-x-5 gap-y-1 text-sm text-ink-3 pointer-fine:flex">
          {[
            ["F2", "Scan"],
            ["F4", "Customer"],
            ["F8", "Payment"],
            ["F9", "Complete sale"],
          ].map(([key, text]) => (
            <span key={key}>
              <Kbd>{key}</Kbd> {text}
            </span>
          ))}
        </p>
      </div>

      <form
        noValidate
        aria-label="Payment"
        onSubmit={(e) => {
          e.preventDefault();
          void sell();
        }}
        className="lg:sticky lg:top-28"
      >
        <Panel>
          <div className="flex flex-col gap-4">
            <Field label="Customer">
              <CustomerPicker
                value={customer}
                placeholder="Walk-in customer"
                triggerRef={customerRef}
                onPick={(c) => change({ customer: { id: c.id, name: c.name } })}
                onClear={() => change({ customer: null })}
              />
            </Field>
            {quoteError ? (
              <Notice tone="bad" title="This bill cannot be priced">
                {explain(quoteError)}
              </Notice>
            ) : quote ? (
              <TotalsBlock totals={quote.totals} stale={!current} />
            ) : (
              <div className="flex items-baseline justify-between border-t border-line-strong pt-2">
                <span className="font-[620]">Total</span>
                <span className="figure-type text-xl text-ink-3">{inr("0")}</span>
              </div>
            )}
            <Tenders
              entries={entries}
              onChange={(e) => change({ entries: e })}
              settlement={current ? settlement : null}
              firstRef={payRef}
            />
            <div aria-live="polite" className="flex flex-col gap-3">
              {settlement && !isZero(settlement.change) && (
                <p className="flex items-baseline justify-between">
                  <span className="font-[620]">Change</span>
                  <span className="figure-type text-xl">{inr(settlement.change)}</span>
                </p>
              )}
              {problem && (tried || entries.some((e) => e.amount)) && <Notice tone="wait">{problem}</Notice>}
              <Problem>{error}</Problem>
            </div>
            <Button type="submit" variant="primary" size="lg" pending={pending} disabled={!items || !!quoteError}>
              {settlement && !problem && !isZero(settlement.balance)
                ? `Complete, ${inr(settlement.balance)} on credit`
                : "Complete sale"}
            </Button>
            {lines.length > 0 && (
              <Button variant="ghost" onClick={() => setClearing(true)} disabled={pending}>
                Clear bill
              </Button>
            )}
          </div>
        </Panel>
      </form>
      <ConfirmDialog
        open={clearing}
        onOpenChange={setClearing}
        title="Clear this bill?"
        description="All items and payments on it are removed. Nothing has been sold yet."
        confirmLabel="Clear bill"
        cancelLabel="Keep bill"
        danger
        onConfirm={() => {
          setCart(newCart());
          setTried(false);
          setError(null);
        }}
      />
    </div>
  );
}

/** Every counter numbers its bills in its own series, so that it can bill without the server. */
function TillSetup({ onDone }: { onDone: () => void }) {
  const tills = useQuery({ queryKey: ["tills"], queryFn: native.tills });
  const warehouses = useQuery({ queryKey: ["warehouses"], queryFn: native.warehouses });
  const finish = () => {
    refresh();
    onDone();
  };
  const create = useForm({ name: "", warehouse_id: "" }, async (v) => {
    await native.registerTill({ name: v.name.trim(), warehouse_id: blank(v.warehouse_id) });
    finish();
  });
  const reuse = useForm({ id: "" }, async (v) => {
    await native.useTill(v.id);
    finish();
  });
  return (
    <div className="mx-auto max-w-xl">
      <PageHeader title="Set up this till" meta="Needed once on this device, with an internet connection." />
      <Panel title="New till">
        <form {...create.form} className="flex flex-col gap-4">
          <Problem>{create.problem}</Problem>
          <Field label="Name" hint="Where it stands, for example Front counter" required>
            <Input maxLength={100} autoFocus {...create.bind("name")} />
          </Field>
          <Field label="Sells from">
            <Select
              {...create.bind("warehouse_id")}
              placeholder="Default warehouse"
              options={(warehouses.data ?? []).map((w) => [w.id, w.name] as const)}
            />
          </Field>
          <Button type="submit" variant="primary" pending={create.pending} disabled={!create.values.name.trim()}>
            Register till
          </Button>
        </form>
      </Panel>
      {!!tills.data?.length && (
        <Panel title="Or continue an existing till" className="mt-5">
          <form {...reuse.form} className="flex flex-col gap-4">
            <Problem>{reuse.problem}</Problem>
            <Notice tone="wait">
              Choose a till only if this is the same computer, or the old one will never bill again. Two devices on one
              till print the same bill numbers.
            </Notice>
            <Field label="Till" required>
              <Select
                {...reuse.bind("id")}
                placeholder="Choose"
                options={tills.data.map((t) => [t.id, `${t.code}, ${t.name}`] as const)}
              />
            </Field>
            <Button type="submit" pending={reuse.pending} disabled={!reuse.values.id}>
              Continue this till
            </Button>
          </form>
        </Panel>
      )}
      {tills.error && <Problem>{explain(tills.error)}</Problem>}
    </div>
  );
}
