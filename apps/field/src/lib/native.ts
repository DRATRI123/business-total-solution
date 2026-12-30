/** The app's Rust commands. All data and all arithmetic on money, tax and stock come from there. */
import type {
  CatalogItem,
  Customer,
  CustomerInput,
  Decimal,
  Device,
  DeviceInput,
  Me,
  MutationKind,
  OrderInput,
  OrderItemInput,
  PaymentInput,
  PaymentMethod,
  PosSaleInput,
  PosTender,
  Quote,
  QuoteLine,
  Totals,
  VisitInput,
  Warehouse,
} from "@businessos/api-client";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export interface AppState {
  platform: string;
  server: string | null;
  session: { me: Me; device: Device | null } | null;
}
export interface SyncStatus {
  state: "idle" | "syncing" | "offline" | "unauthorized" | "server_error" | "failed";
  pending: number;
  rejected: number;
  affected: number;
  last_success: string | null;
  last_error: { code: string; detail?: { error_code?: string } } | null;
  next_attempt: string | null;
}
export type CatalogHit = CatalogItem & { available: Decimal };
export type CustomerView = Customer & {
  is_local: boolean;
  estimated_outstanding: Decimal;
  pending_orders: Decimal;
  /** null when no limit is enforced */
  credit_available: Decimal | null;
};
export type Draft =
  | { kind: "order.create"; payload: OrderInput }
  | { kind: "pos_sale.create"; payload: PosSaleInput }
  | { kind: "payment.create"; payload: PaymentInput }
  | { kind: "visit.create"; payload: VisitInput }
  | { kind: "customer.create"; payload: CustomerInput & { id: string } };
export type DraftOf<K extends MutationKind> = Extract<Draft, { kind: K }>;
export type RecordStatus = "pending" | "applied" | "rejected" | "discarded";
export type PricedLine = QuoteLine & { sku: string; hsn_code: string | null; unit: string; mrp: Decimal | null };
export interface Priced {
  lines: PricedLine[];
  totals: Totals;
  place_of_supply: string;
}
export type LocalRecord = Draft & {
  id: string;
  status: RecordStatus;
  customer_id: string | null;
  customer_name: string | null;
  document_no: string | null;
  grand_total: Decimal | null;
  server_total: Decimal | null;
  total_differs: boolean;
  priced: Priced | null;
  error_code: string | null;
  error_message: string | null;
  warnings: string[];
  discard_reason: string | null;
  created_at: string;
  affected_by: string[];
};
export interface TenderEntry {
  method: PaymentMethod;
  /** null while nothing is typed */
  amount: Decimal | null;
  reference: string | null;
}
export interface Settlement {
  tenders: PosTender[];
  change: Decimal;
  balance: Decimal;
  problem: "invalid" | "too_much" | "not_paid" | "credit_exceeded" | null;
  credit_available: Decimal | null;
  rest: Decimal;
  quick_cash: Decimal[];
}
export type SaleQuote = Priced & { short: string[]; settlement: Settlement };
export type OrderQuote = Quote & { short: string[]; over_credit: boolean };
export interface Receipt {
  seller: string;
  seller_address: string | null;
  seller_phone: string | null;
  seller_gstin: string | null;
  bill_no: string;
  billed_at: string;
  customer: string | null;
  customer_gstin: string | null;
  lines: PricedLine[];
  totals: Totals;
  hsn: { hsn_code: string | null; gst_rate: Decimal; taxable: Decimal; tax: Decimal }[];
  quantity: Decimal;
  paid: PosTender[];
  change: Decimal;
  balance_due: Decimal;
}
export interface FinishedSale {
  record: LocalRecord;
  settlement: Settlement;
  receipt: Receipt;
}
export interface Refused {
  record: LocalRecord;
  dependents: LocalRecord[];
}
export interface RecordFilter {
  kind?: MutationKind | null;
  status?: RecordStatus | null;
  customer_id?: string | null;
  limit?: number;
}

export class Failure extends Error {
  constructor(
    readonly code: string,
    message: string,
    readonly detail: Record<string, unknown> = {},
  ) {
    super(message);
  }
}

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (e) {
    if (typeof e === "object" && e !== null && "code" in e) {
      const { code, message, detail } = e as { code: string; message: string; detail?: unknown };
      throw new Failure(code, message, typeof detail === "object" && detail ? { ...detail } : {});
    }
    // Tauri itself refused the arguments; the screens check what is typed, so this is a bug.
    throw new Failure("INTERNAL", String(e));
  }
}

export const native = {
  start: () => call<AppState>("start"),
  signIn: (server: string, email: string, password: string) => call<AppState>("sign_in", { server, email, password }),
  signOut: () => call<AppState>("sign_out"),
  status: () => call<SyncStatus>("sync_status"),
  waitingDays: () => call<number | null>("waiting_days"),
  syncNow: () => call<null>("sync_now"),
  onStatus: (f: (s: SyncStatus) => void) => listen<SyncStatus>("sync-status", (e) => f(e.payload)),
  scan: (code: string) => call<CatalogHit[]>("scan", { code }),
  searchCatalog: (q: string) => call<CatalogHit[]>("search_catalog", { q }),
  searchCustomers: (q: string, limit = 50) => call<CustomerView[]>("search_customers", { q, limit }),
  customer: (id: string) => call<CustomerView>("customer", { id }),
  warehouses: () => call<Warehouse[]>("warehouses"),
  quoteOrder: (order: OrderInput) => call<OrderQuote>("quote_order", { order }),
  quoteSale: (customerId: string | null, items: OrderItemInput[], tenders: TenderEntry[]) =>
    call<SaleQuote>("quote_sale", { customerId, items, tenders }),
  completeSale: (sale: {
    id: string;
    customer_id: string | null;
    items: OrderItemInput[];
    tenders: TenderEntry[];
    expected_total: Decimal;
  }) => call<FinishedSale>("complete_sale", { sale }),
  settleRecord: (id: string, customerId: string | null, tenders: TenderEntry[]) =>
    call<Settlement>("settle_record", { id, customerId, tenders }),
  receipt: (id: string) => call<Receipt>("receipt", { id }),
  save: (draft: Draft) => call<LocalRecord>("save_record", { draft }),
  retry: (id: string, draft: Draft | null) => call<LocalRecord>("retry_record", { id, draft }),
  discard: (id: string, reason: string) => call<LocalRecord>("discard_record", { id, reason }),
  record: (id: string) => call<LocalRecord>("record", { id }),
  records: (filter: RecordFilter) => call<LocalRecord[]>("records", { filter }),
  refused: () => call<Refused[]>("refused_records"),
  tills: () => call<Device[]>("list_tills"),
  registerTill: (till: DeviceInput) => call<Device>("register_till", { till }),
  useTill: (id: string) => call<Device>("use_till", { id }),
  releaseTill: () => call<null>("release_till"),
};
