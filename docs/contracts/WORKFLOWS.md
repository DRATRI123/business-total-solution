# Business workflows and posting rules

Shared rules live in `crates/domain`; server side effects go through `backend/rust-core/src/kernel`.

## Order lifecycle
`pending_approval → approved → invoiced → dispatched → delivered`; `cancelled` from the first two only.
Any other transition is 409 INVALID_STATE. Lock the order row (`FOR UPDATE`) before checking state.

1. **Create**: price every line with `resolve_price` (customer list → channel list → base). Tax with `compute_line`;
   supply is intra-state when the *warehouse's* state equals the place of supply, which is the customer's state
   (for `pos`: the warehouse's state, as goods are handed over there). No stock or ledger effect.
2. **Approve**: customer must be `approved` (else CUSTOMER_NOT_APPROVED). Lock the customer row, then credit check:
   receivable balance + other approved uninvoiced orders + this order ≤ limit. Then `stock::reserve_order`.
3. **Invoice**: `stock::consume_order`; one invoice line per batch, split with `gst::split_line` so the lines add up
   to the order. Series `INV`. Due date = invoice date + credit days. Snapshot seller and buyer.
4. **Dispatch / deliver**: shipment record.
5. **Cancel**: releases reservations. After invoicing use a return.

**POS** does 1 to 3 in one transaction with `issue_fefo`, status `delivered`, plus one receipt per tender, allocated to
the invoice. Tenders below the total need customer credit (walk-in has none); above the total is invalid.
Online POS bills use series `POS`.

**Offline POS bill**: the sale already happened, so stock shortage or a price that has since changed is accepted with
a warning, never rejected. The bill number must belong to the device's series and fiscal year. The server recomputes
the total from the submitted line prices and rejects a mismatch. `billed_at` decides the invoice date.

## Returns
Per invoice line, returned quantity may never exceed what was sold. Amounts come from `split_line` on cumulative
quantity. The credit note that completes a full return takes the invoice's remaining value so both net to zero.
Restocked goods go back to the original warehouse and batch at the original cost. The credit note settles the invoice
up to its amount due; the rest stays as customer advance on the receivable account.

## Advances and refunds
A customer's advance is their receipts not allocated plus credit-note remainders, less earlier uses (`advance_uses`).
It can be applied to open invoices (settles them; no journal entry, as both sit on Receivable) or paid out: a payment with
direction `out` to a customer is a refund, never above the available advance, consumed oldest first. Orders are not blocked by it.

## Several GST registrations
The seller on an invoice is the warehouse's registration. A warehouse outside the organization's state must have its own
GSTIN before anything is quoted, approved or sold from it (409 INVALID_STATE). A transfer between warehouses of different
states is a taxable supply between two registrations and is refused until transfer invoices exist.

**Without a registration** (no GSTIN of the warehouse, nor of the organization in the same state) sales carry 0% GST, and
GST paid on purchases is not input credit but part of the goods' cost (`gst::sale_rate`, `gst::registration`). An order
is priced with the registration at that moment; if the seller gets or loses its GSTIN before approval or invoicing, both
are refused (409 INVALID_STATE) and the order must be entered again. Offline tills learn of a changed GSTIN when their session renews, within about 15
minutes of being online; until then their bills are accepted with a warning about the rate.

## Closed periods and back dates
`PUT /accounting/closed-period` closes the books up to a date. `ledger::post` refuses any entry on or before it (409
PERIOD_CLOSED), offline bills included, so tills must be synced before a period is closed. Without `accounting.read`,
receipts and offline bills can be dated back at most 31 days.

An offline bill that differs from the server (price, GST rate, stock, credit) is still booked, because the goods are gone.
The differences are returned as warnings and recorded in the audit log as `offline_bill.accepted_with_differences`. A bill
number more than 10,000 beyond the till's last known one is refused.

## Journal postings (`ref_type`, unique per document)
| Document | Debit | Credit |
|---|---|---|
| Goods received after they were sold (`shortfall_cost`): (real cost - cost used) x quantity covered; reversed when negative | Cost of goods | Inventory |
| `goods_receipt` | Inventory (taxable), Input GST (added to Inventory without a registration) | Payable [supplier] |
| `invoice` | Receivable [customer] | Sales (taxable), Output GST, Round off |
| `invoice_cogs` | Cost of goods (qty × average cost) | Inventory |
| `credit_note` | Sales returns, Output GST, Round off | Receivable [customer] |
| `credit_note_cogs` | Inventory (restocked at cost) | Cost of goods |
| `payment` in | Cash (cash) or Bank (all else) | Receivable [customer] |
| `payment` out | Payable [supplier], or Receivable [customer] for a refund | Cash or Bank |
| `stock_adjustment` | Inventory (gain) or Stock adjustment (loss) | the other |
| `opening_stock` | Inventory | Opening equity |

Transfers between warehouses move cost with the goods and post nothing.
All rounding is `gst::round2`. Inventory values are `round2(qty × cost)` per line.

## Offline sync
Client: SQLite → outbox → push → pull. Mutations are immutable and pushed in creation order, so an order for a
customer created offline follows that customer. The server decides each once (`applied` or `rejected`) and replays the
verdict. The server is authoritative for master data; clients never edit it offline, so there is no merge. A rejected
mutation stays visible on the device and in `/sync/rejected` until a person resolves it. Transient failures are never
recorded as a verdict.
