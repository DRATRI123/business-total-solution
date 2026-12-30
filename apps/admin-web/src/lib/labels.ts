import type {
  Channel,
  CampaignStatus,
  CustomerType,
  InvoicePaymentStatus,
  MarketingChannel,
  MessageStatus,
  MovementKind,
  MutationKind,
  OrderStatus,
  PartyStatus,
  PaymentMethod,
  Permission,
  PriceSource,
  PurchaseOrderStatus,
} from "@businessos/api-client";
import type { Tone } from "@businessos/ui";

export const options = <K extends string>(labels: Record<K, string>) => Object.entries(labels) as [K, string][];

export const CHANNELS: Record<Channel, string> = {
  retail: "Retail",
  wholesale: "Wholesale",
  distributor: "Distributor",
  dealer: "Dealer",
  mr: "Medical representative",
  field_sales: "Field sales",
  direct: "Direct",
  ecommerce: "Ecommerce",
  marketplace: "Marketplace",
  customer_portal: "Customer portal",
  distributor_portal: "Distributor portal",
  pos: "Counter",
  phone: "Phone",
  whatsapp: "WhatsApp",
};
export const CUSTOMER_TYPES: Record<CustomerType, string> = {
  consumer: "Consumer",
  retailer: "Retailer",
  wholesaler: "Wholesaler",
  distributor: "Distributor",
  dealer: "Dealer",
  doctor: "Doctor",
  institution: "Institution",
};
export const PARTY_STATUS: Record<PartyStatus, string> = {
  pending: "Pending approval",
  approved: "Approved",
  blocked: "Blocked",
};
export const ORDER_STATUS: Record<OrderStatus, string> = {
  pending_approval: "Pending approval",
  approved: "Approved",
  invoiced: "Invoiced",
  dispatched: "Dispatched",
  delivered: "Delivered",
  cancelled: "Cancelled",
};
export const PAYMENT_STATUS: Record<InvoicePaymentStatus, string> = {
  unpaid: "Unpaid",
  partial: "Partly paid",
  paid: "Paid",
  overdue: "Overdue",
};
export const PO_STATUS: Record<PurchaseOrderStatus, string> = {
  ordered: "Ordered",
  partially_received: "Partly received",
  received: "Received",
  cancelled: "Cancelled",
};
export const METHODS: Record<PaymentMethod, string> = {
  cash: "Cash",
  upi: "UPI",
  card: "Card",
  bank_transfer: "Bank transfer",
  cheque: "Cheque",
};
export const MOVEMENTS: Record<MovementKind, string> = {
  opening: "Opening stock",
  purchase: "Purchase",
  sale: "Sale",
  sale_return: "Sales return",
  purchase_return: "Purchase return",
  transfer_out: "Transfer out",
  transfer_in: "Transfer in",
  adjustment: "Adjustment",
};
export const PRICE_SOURCES: Record<PriceSource, string> = {
  customer_list: "Customer price list",
  channel_list: "Channel price list",
  base: "Standard price",
};
export const MUTATIONS: Record<MutationKind, string> = {
  "order.create": "Order",
  "pos_sale.create": "Counter sale",
  "payment.create": "Payment",
  "visit.create": "Visit",
  "customer.create": "New customer",
};
export const MARKETING_CHANNELS: Record<MarketingChannel, string> = {
  email: "Email",
  sms: "SMS",
  whatsapp: "WhatsApp",
};
export const CAMPAIGN_STATUS: Record<CampaignStatus, string> = {
  draft: "Draft",
  scheduled: "Scheduled",
  sending: "Sending",
  completed: "Completed",
  cancelled: "Cancelled",
  failed: "Failed",
};
export const MESSAGE_STATUS: Record<MessageStatus, string> = {
  queued: "Queued",
  sending: "Sending",
  sent: "Sent",
  delivered: "Delivered",
  opened: "Opened",
  clicked: "Clicked",
  bounced: "Bounced",
  failed: "Failed",
  suppressed: "Suppressed",
};
/** Journal documents, from the posting table in WORKFLOWS.md. */
export const REF_TYPES: Record<string, string> = {
  goods_receipt: "Goods receipt",
  invoice: "Invoice",
  invoice_cogs: "Cost of goods",
  credit_note: "Credit note",
  credit_note_cogs: "Returned goods",
  payment: "Payment",
  stock_adjustment: "Stock adjustment",
  opening_stock: "Opening stock",
};
export const refType = (t: string) => REF_TYPES[t] ?? humanize(t);

const TONES: Record<string, Tone> = {
  pending: "wait",
  pending_approval: "wait",
  partial: "wait",
  partially_received: "wait",
  scheduled: "wait",
  sending: "info",
  approved: "info",
  invoiced: "brand",
  dispatched: "brand",
  ordered: "info",
  delivered: "ok",
  received: "ok",
  paid: "ok",
  completed: "ok",
  opened: "ok",
  clicked: "ok",
  overdue: "bad",
  blocked: "bad",
  failed: "bad",
  bounced: "bad",
};
export const tone = (status: string): Tone => TONES[status] ?? "neutral";

export const humanize = (key: string) => {
  const text = key.replace(/[._-]+/g, " ").trim();
  return text.charAt(0).toUpperCase() + text.slice(1);
};

export const PERMISSION_GROUPS: { title: string; items: [Permission, string][] }[] = [
  {
    title: "Sales",
    items: [
      ["orders.read", "See own orders"],
      ["orders.read_all", "See everyone's orders"],
      ["orders.create", "Create orders"],
      ["orders.approve", "Approve and cancel orders"],
      ["orders.override_price", "Change prices and give discounts"],
      ["orders.override_credit", "Approve over the credit limit and set credit terms"],
      ["orders.fulfil", "Dispatch and deliver"],
      ["pos.sell", "Sell at the counter"],
    ],
  },
  {
    title: "Invoices and money",
    items: [
      ["invoices.read", "See invoices and credit notes"],
      ["invoices.create", "Issue invoices"],
      ["returns.create", "Accept returns"],
      ["payments.read", "See payments and ledgers"],
      ["payments.create", "Record payments"],
      ["accounting.read", "See accounts and the trial balance, and date documents back"],
      ["accounting.close", "Close and reopen the books"],
      ["reports.read", "See dashboard and reports"],
    ],
  },
  {
    title: "Customers and field work",
    items: [
      ["customers.read", "See customers"],
      ["customers.write", "Add and edit customers"],
      ["visits.create", "Log and see own visits"],
      ["visits.read_all", "See everyone's visits"],
      ["marketing.read", "See campaigns and insights"],
      ["marketing.manage", "Create and send campaigns"],
    ],
  },
  {
    title: "Products and stock",
    items: [
      ["products.read", "See products"],
      ["products.write", "Add and edit products"],
      ["pricing.read", "See price lists"],
      ["pricing.write", "Edit price lists"],
      ["inventory.read", "See stock"],
      ["inventory.write", "Adjust and transfer stock, manage warehouses"],
    ],
  },
  {
    title: "Buying",
    items: [
      ["suppliers.read", "See suppliers"],
      ["suppliers.write", "Add and edit suppliers"],
      ["purchases.read", "See purchases and cost prices"],
      ["purchases.write", "Order and receive goods"],
    ],
  },
  {
    title: "Administration",
    items: [
      ["org.manage", "Edit the organization"],
      ["users.read", "See users and roles"],
      ["users.manage", "Manage users, roles and territories"],
      ["audit.read", "See the audit log"],
      ["sync.manage", "Resolve sync issues"],
    ],
  },
];
