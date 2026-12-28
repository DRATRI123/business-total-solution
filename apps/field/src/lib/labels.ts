import type { Channel, CustomerType, MutationKind, PartyStatus, PaymentMethod } from "@businessos/api-client";
import { inr } from "@businessos/format";
import type { Tone } from "@businessos/ui";
import { Failure, type LocalRecord, type RecordStatus, type Settlement } from "./native";

export const options = <K extends string>(labels: Record<K, string>) => Object.entries(labels) as [K, string][];

export const METHODS: Record<PaymentMethod, string> = {
  cash: "Cash",
  upi: "UPI",
  card: "Card",
  bank_transfer: "Bank transfer",
  cheque: "Cheque",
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
  pending: "Waiting for approval",
  approved: "Approved",
  blocked: "Blocked",
};
/** Channels somebody outside the office takes orders for; the channel can decide the price list. */
export const ORDER_CHANNELS: Partial<Record<Channel, string>> = {
  mr: "Medical representative",
  field_sales: "Field sales",
  distributor: "Distributor",
  dealer: "Dealer",
  wholesale: "Wholesale",
  retail: "Retail",
  phone: "Phone",
  whatsapp: "WhatsApp",
};
export const KINDS: Record<MutationKind, string> = {
  "order.create": "Order",
  "pos_sale.create": "Counter sale",
  "payment.create": "Payment",
  "visit.create": "Visit",
  "customer.create": "New customer",
};
export const STATUS: Record<RecordStatus, [label: string, tone: Tone]> = {
  pending: ["Waiting to send", "wait"],
  applied: ["Saved on the server", "ok"],
  rejected: ["Refused", "bad"],
  discarded: ["Discarded", "neutral"],
};

export const sentence = (s: string) => {
  const t = s.trim().replace(/_/g, " ");
  return t && t[0]!.toUpperCase() + t.slice(1) + (/[.!?]$/.test(t) ? "" : ".");
};
const field = (name: string) => name.replace(/^items\[\d+\]\./, "").replace(/_/g, " ");

export function tenderProblem(s: Settlement) {
  switch (s.problem) {
    case "invalid":
      return "Enter amounts as numbers, for example 250 or 99.50.";
    case "too_much":
      return "UPI, card and bank amounts cannot be more than the bill.";
    case "not_paid":
      return "The bill is not fully paid.";
    case "credit_exceeded":
      return `Only ${inr(s.credit_available)} of this customer's credit is left.`;
    case null:
      return null;
  }
}

/** Any error in words that say what to do next. */
export function explain(e: unknown): string {
  if (!(e instanceof Failure)) return e instanceof Error ? e.message : "Something went wrong.";
  const d = e.detail as Record<string, string>;
  switch (e.code) {
    case "INVALID":
      return sentence(`${field(d["field"] ?? "")} ${d["problem"]}`);
    case "PERMISSION_DENIED":
      return "Your role does not allow this. Ask your administrator.";
    case "NOT_FOUND":
      return `This ${d["entity"]} is not on this device. Sync and try again.`;
    case "NOT_READY":
      return "This device has no data yet. Connect to the internet and sync once.";
    case "CUSTOMER_NOT_APPROVED":
      return "This customer is not approved for sales. Ask the office to approve them, or choose another customer.";
    case "CREDIT_EXCEEDED":
      return `${inr(d["due"])} would stay unpaid, but only ${inr(d["available"])} credit is left.`;
    case "DEVICE_NOT_ASSIGNED":
      return "Set up the till first.";
    case "DEVICE_INACTIVE":
      return "This till has been switched off by the office. Set up another one.";
    case "DEVICE_IN_USE":
      return "Another account on this computer already bills as this till. Register a separate till.";
    case "PENDING_ITEMS":
      return "Some bills of this till have not reached the server yet. Sync first.";
    case "WRONG_KEY":
      return "The saved data on this device cannot be opened: it is damaged or its key has changed. Nothing was deleted.";
    case "SCHEMA_TOO_NEW":
      return "The saved data was written by a newer version of this app. Update the app.";
    case "STORAGE":
      return `This device could not save or read data. Check that the disk is not full. (${e.message})`;
    case "SYNC":
      switch (d["kind"]) {
        case "offline":
          return "The server cannot be reached. Check the internet connection.";
        case "unauthorized":
          return "Your session has ended. Sign in again.";
        case "server":
          if (e.detail["status"] === 429) return "Too many attempts. Wait a few minutes and try again.";
          return "The server has a problem. Try again in a few minutes.";
        default:
          return sentence(d["message"] ?? e.message);
      }
    default:
      return sentence(e.message);
  }
}

/** Why the server refused a record, and what helps. */
export function refusal(r: LocalRecord): { reason: string; help: string } {
  const message = r.error_message ?? "The server gave no reason";
  // "items[0].variant_id: Triphala is not active" says enough without the path.
  const reason = sentence(message.replace(/^\w+\[\d+\][\w.]*: /, ""));
  const isBill = r.kind === "pos_sale.create";
  if (r.affected_by.length)
    return {
      reason: "The record it belongs to was refused or discarded.",
      help: "Correct that one first and then send this again. If that one was discarded, correct or discard this too.",
    };
  switch (r.error_code) {
    case "PERIOD_CLOSED":
      return {
        reason: "The office has closed the books for the date of this record.",
        help: isBill
          ? "The customer has the bill, so keep it. Ask the office to open the period again, then send it again unchanged."
          : "Ask the office to open the period again, or which later date to use. Then correct it or send it again.",
      };
    case "VALIDATION_FAILED":
      if (message.startsWith("offline.invoice_no"))
        return {
          reason: "This bill number is far ahead of the last one the server has from this till.",
          help: "Do not discard it: the customer has the bill. Ask the office to check this till.",
        };
      if (/^(offline\.billed_at|paid_at): is more than/.test(message))
        return {
          reason: "This record reached the server too late for your role.",
          help: isBill
            ? "The customer has the bill, so keep it. Ask the office to allow this user the accounts, then send it again unchanged."
            : "Ask the office which date to use, then correct it.",
        };
      return { reason, help: "Correct the record and send it again." };
    case "NOT_FOUND":
      return {
        reason,
        help: "If you have just corrected the record it belongs to, send this again. Otherwise choose again what it refers to.",
      };
    case "FORBIDDEN":
      return { reason: "Your role does not allow this.", help: "Ask your administrator, then send it again." };
    case "CUSTOMER_NOT_APPROVED":
      return {
        reason: "The office has not approved this customer, or has blocked them.",
        help: "Send it again after they are approved, or choose another customer.",
      };
    case "CREDIT_LIMIT_EXCEEDED":
      return {
        reason: "It goes over the customer's credit limit.",
        help: "Collect a payment or ask for a higher limit, then send it again.",
      };
    case "INSUFFICIENT_STOCK":
      return { reason: "There is not enough stock.", help: "Lower the quantity, or send it again later." };
    case "DUPLICATE":
      return { reason, help: "It may have been entered already. Check with the office before you send it again." };
    default:
      return { reason, help: "Send it again, or ask the office if it is refused once more." };
  }
}
