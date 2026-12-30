import type { components } from "./schema";

type S = components["schemas"];

export interface Page<T> {
  items: T[];
  total: number;
  page: number;
  per_page: number;
}

/** Decimal carried as a string. Do arithmetic with a decimal library, never with floats. */
export type Decimal = string;

export type RegisterOrganizationRequest = S["RegisterOrganizationRequest"];
export type LoginRequest = S["LoginRequest"];
export type SessionResponse = S["SessionResponse"];
export type Me = S["Me"];
export type Organization = S["Organization"];
export type OrganizationInput = S["OrganizationInput"];
export type User = S["User"];
export type CreateUserRequest = S["CreateUserRequest"];
export type UpdateUserRequest = S["UpdateUserRequest"];
export type Role = S["Role"];
export type RoleInput = S["RoleInput"];
export type Territory = S["Territory"];
export type TerritoryInput = S["TerritoryInput"];
export type AuditEntry = S["AuditEntry"];

export type Category = S["Category"];
export type CategoryInput = S["CategoryInput"];
export type Product = S["Product"];
export type ProductInput = S["ProductInput"];
export type Variant = S["Variant"];
export type VariantInput = S["VariantInput"];
export type CatalogItem = S["CatalogItem"];
export type PriceList = S["PriceList"];
export type PriceListInput = S["PriceListInput"];
export type PriceListItem = S["PriceListItem"];
export type PriceListItemInput = S["PriceListItemInput"];
export type Channel = S["Channel"];
export type PriceSource = S["PriceSource"];

export type Customer = S["Customer"];
export type CustomerInput = S["CustomerInput"];
export type CustomerType = S["CustomerType"];
export type PartyStatus = S["PartyStatus"];
export type Supplier = S["Supplier"];
export type SupplierInput = S["SupplierInput"];
export type PartyLedger = S["PartyLedger"];
export type LedgerLine = S["LedgerLine"];

export type Warehouse = S["Warehouse"];
export type WarehouseInput = S["WarehouseInput"];
export type StockRow = S["StockRow"];
export type StockMovement = S["StockMovement"];
export type MovementKind = S["MovementKind"];
export type AdjustmentRequest = S["AdjustmentRequest"];
export type TransferRequest = S["TransferRequest"];
export type BatchInput = S["BatchInput"];
export type Created = S["Created"];

export type PurchaseOrder = S["PurchaseOrder"];
export type PurchaseOrderItem = S["PurchaseOrderItem"];
export type PurchaseOrderInput = S["PurchaseOrderInput"];
export type PurchaseOrderStatus = S["PurchaseOrderStatus"];
export type GoodsReceipt = S["GoodsReceipt"];
export type GoodsReceiptInput = S["GoodsReceiptInput"];

export type OrderInput = S["OrderInput"];
export type OrderItemInput = S["OrderItemInput"];
export type OrderStatus = S["OrderStatus"];
export type OrderSummary = S["OrderSummary"];
export type Order = S["Order"];
export type OrderItem = S["OrderItem"];
export type Quote = S["Quote"];
export type QuoteLine = S["QuoteLine"];
export type Totals = S["Totals"];
export type ApproveOrderRequest = S["ApproveOrderRequest"];
export type DispatchRequest = S["DispatchRequest"];
export type Invoice = S["Invoice"];
export type InvoiceItem = S["InvoiceItem"];
export type InvoiceParty = S["InvoiceParty"];
export type InvoiceSummary = S["InvoiceSummary"];
export type InvoicePaymentStatus = S["InvoicePaymentStatus"];
export type CreditNote = S["CreditNote"];
export type ReturnRequest = S["ReturnRequest"];
export type PosSaleInput = S["PosSaleInput"];
export type PosSaleResult = S["PosSaleResult"];
export type PosTender = S["PosTender"];

export type Payment = S["Payment"];
export type AllocationInput = S["AllocationInput"];
export type PaymentInput = S["PaymentInput"];
export type PaymentMethod = S["PaymentMethod"];
export type PaymentDirection = S["PaymentDirection"];
export type CustomerAdvance = S["CustomerAdvance"];
export type ApplyAdvanceRequest = S["ApplyAdvanceRequest"];
export type ApplyAdvanceResult = S["ApplyAdvanceResult"];
export type TrialBalance = S["TrialBalance"];
export type ClosedPeriod = S["ClosedPeriod"];
export type DashboardSummary = S["DashboardSummary"];
export type SalesPoint = S["SalesPoint"];
export type GstSummary = S["GstSummary"];
export type ReceivableAgingRow = S["ReceivableAgingRow"];

export type Visit = S["Visit"];
export type VisitInput = S["VisitInput"];
export type Device = S["Device"];
export type DeviceInput = S["DeviceInput"];
export type DeviceUpdate = S["DeviceUpdate"];
export type PushRequest = S["PushRequest"];
export type PushResponse = S["PushResponse"];
export type PullResponse = S["PullResponse"];
export type StockLevel = S["StockLevel"];
export type RejectedMutation = S["RejectedMutation"];
export type MutationKind = S["MutationKind"];

// Marketing service: mirrors backend/python-services/src/businessos_services/schemas.py.

export type MarketingChannel = "email" | "sms" | "whatsapp";
export type RuleField =
  | "customer_type"
  | "state_code"
  | "territory_id"
  | "last_purchase_days"
  | "order_count"
  | "total_spent"
  | "bought_variant_id"
  | "bought_category_id"
  | "created_days";
export type RuleOp = "eq" | "ne" | "in" | "gte" | "lte";
/** `in` takes a list; the other operators take one value. Counts are numbers, amounts decimal strings. */
export interface SegmentRule {
  field: RuleField;
  op: RuleOp;
  value: string | number | (string | number)[];
}
export interface SegmentRules {
  all: SegmentRule[];
}
export interface SegmentInput {
  name: string;
  rules: SegmentRules;
}
export interface Segment extends SegmentInput {
  id: string;
  created_by: string;
  created_at: string;
}
export interface SegmentPreview {
  total: number;
  reachable: number;
  sample: { party_id: string; name: string }[];
}
export type CampaignStatus = "draft" | "scheduled" | "sending" | "completed" | "cancelled" | "failed";
export interface CampaignInput {
  name: string;
  channel: MarketingChannel;
  segment_id: string;
  /** Email: subject line. WhatsApp: approved template name, e.g. diwali_offer:en. SMS: DLT template id or null. */
  subject?: string | null;
  body: string;
}
/** `sent`, `delivered` and `opened` are cumulative. `simulated` messages were handled by the sandbox, never sent. */
export type CampaignStats = Record<
  "total" | "queued" | "sent" | "delivered" | "opened" | "clicked" | "bounced" | "failed" | "suppressed" | "simulated",
  number
>;
export interface Campaign extends CampaignInput {
  id: string;
  segment_name: string;
  subject: string | null;
  status: CampaignStatus;
  scheduled_at: string | null;
  started_at: string | null;
  completed_at: string | null;
  failure_reason: string | null;
  created_by: string;
  created_at: string;
  updated_at: string;
  stats: CampaignStats;
  /** Messages were, or now would be, only simulated. */
  sandbox: boolean;
}
export type MessageStatus =
  "queued" | "sending" | "sent" | "delivered" | "opened" | "clicked" | "bounced" | "failed" | "suppressed";
export interface CampaignMessage {
  id: string;
  campaign_id: string;
  party_id: string;
  party_name: string;
  recipient: string;
  status: MessageStatus;
  sandbox: boolean;
  attempts: number;
  next_attempt_at: string | null;
  provider_message_id: string | null;
  last_error: string | null;
  sent_at: string | null;
  updated_at: string;
}
export type SuppressionReason = "unsubscribed" | "bounced" | "complaint" | "manual";
export interface SuppressionInput {
  channel: MarketingChannel;
  address: string;
  reason: SuppressionReason;
}
export interface Suppression extends SuppressionInput {
  id: string;
  created_at: string;
}
export interface ProviderInfo {
  channel: MarketingChannel;
  provider: string;
  configured: boolean;
  sandbox: boolean;
  webhook_configured: boolean;
}
export interface CustomerScore {
  party_id: string;
  name: string;
  customer_type: CustomerType;
  last_purchase_date: string;
  recency_days: number;
  frequency: number;
  monetary: Decimal;
  /** 1 (worst) to 5; null with fewer than 5 customers. */
  r: number | null;
  f: number | null;
  m: number | null;
  group: "champion" | "loyal" | "new" | "at_risk" | "lost" | "regular" | null;
}
export interface RepeatPurchase {
  party_id: string;
  name: string;
  customer_type: CustomerType;
  purchase_count: number;
  last_purchase_date: string;
  median_interval_days: number;
  due_date: string;
  /** Negative while the due date is still ahead. */
  overdue_days: number;
  likely_lapsed: boolean;
}
export interface RepeatPurchasePage extends Page<RepeatPurchase> {
  /** Buyers with too few purchases to judge. */
  insufficient_data_count: number;
}
export interface DemandForecast {
  variant_id: string;
  sku: string;
  product_name: string;
  variant_name: string;
  unit: string;
  forecast_quantity: Decimal | null;
  method: "seasonal_naive" | "moving_average" | "exponential_smoothing" | null;
  backtest_error_percent: Decimal | null;
  backtest_periods: number;
  history_weeks: number;
  insufficient_data: boolean;
  reason: string | null;
}
export interface DemandForecastPage extends Page<DemandForecast> {
  days: number;
  as_of: string;
}
