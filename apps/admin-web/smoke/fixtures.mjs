import { readFileSync } from "node:fs";

const spec = JSON.parse(readFileSync(new URL("../../../packages/api-client/openapi.json", import.meta.url), "utf8"));

// The export names enum values as in Rust, see packages/api-client/scripts/gen-api.mjs.
const snake = (v) => v.replace(/(?<=[a-z])([A-Z])/g, "_$1").toLowerCase();

/** Fails when a mocked body does not match the published schema, so the mocks cannot drift from the contract. */
export function conform(name, value) {
  const problems = [];
  const walk = (schema, v, at) => {
    if (schema.$ref) return walk(spec.components.schemas[schema.$ref.split("/").pop()], v, at);
    const any = schema.oneOf ?? schema.anyOf;
    if (any) return v === null ? undefined : walk(any.find((s) => s.type !== "null") ?? {}, v, at);
    for (const part of schema.allOf ?? []) walk(part, v, at);
    const types = [schema.type ?? []].flat();
    if (v === null) return types.includes("null") || !types.length || problems.push(`${at} is null`);
    if (schema.enum && !schema.enum.some((e) => e === v || snake(e) === v)) problems.push(`${at} is ${v}`);
    if (types.includes("string") && typeof v !== "string") problems.push(`${at} is not a string`);
    if (types.includes("integer") && !Number.isInteger(v)) problems.push(`${at} is not an integer`);
    if (types.includes("boolean") && typeof v !== "boolean") problems.push(`${at} is not a boolean`);
    if (types.includes("array")) v.forEach((x, i) => walk(schema.items ?? {}, x, `${at}[${i}]`));
    for (const key of schema.required ?? []) if (v?.[key] === undefined) problems.push(`${at}.${key} is missing`);
    for (const [key, s] of Object.entries(schema.properties ?? {}))
      if (v?.[key] !== undefined) walk(s, v[key], `${at}.${key}`);
  };
  if (!spec.components.schemas[name]) throw new Error(`no schema ${name}`);
  walk(spec.components.schemas[name], value, name);
  if (problems.length) throw new Error(`mock breaks the contract: ${problems.join(", ")}`);
  return value;
}

const uuid = (n) => `00000000-0000-4000-8000-${String(n).padStart(12, "0")}`;
const now = "2026-12-28T10:00:00Z";
export const ids = { user: uuid(1), org: uuid(2), role: uuid(3), variant: uuid(4), customer: uuid(5), walkin: uuid(6) };

export const me = (role, permissions) =>
  conform("Me", {
    user: {
      id: ids.user,
      email: "user@example.test",
      full_name: "Meera Shah",
      phone: null,
      role_id: ids.role,
      role_name: role,
      territory_id: null,
      is_active: true,
      last_login_at: now,
    },
    organization: {
      id: ids.org,
      name: "Vaidya Herbals",
      legal_name: null,
      gstin: null,
      state_code: "24",
      address: "14 Ring Road, Surat",
      phone: null,
      email: null,
      currency: "INR",
      timezone: "Asia/Kolkata",
    },
    permissions,
  });

export const warehouse = conform("Warehouse", {
  id: uuid(7),
  code: "MAIN",
  name: "Main warehouse",
  state_code: "24",
  gstin: null,
  address: null,
  is_default: true,
  is_active: true,
});

export const variant = conform("CatalogItem", {
  variant_id: ids.variant,
  product_id: uuid(8),
  sku: "ASH-60",
  barcode: "8901234500017",
  name: "Ashwagandha 60 tablets",
  brand: null,
  category_id: null,
  hsn_code: "30049011",
  gst_rate: "5.000",
  unit: "pcs",
  track_batches: true,
  mrp: "349.00",
  sale_price: "299.0000",
  sale_price_includes_tax: true,
  is_active: true,
});

const party = (id, code, name, customer_type, credit_limit) =>
  conform("Customer", {
    id,
    code,
    name,
    customer_type,
    contact_person: null,
    phone: null,
    email: null,
    gstin: null,
    drug_license_no: null,
    state_code: "24",
    billing_address: null,
    shipping_address: null,
    credit_limit,
    credit_days: 15,
    price_list_id: null,
    territory_id: null,
    status: "approved",
    email_opt_in: false,
    sms_opt_in: false,
    whatsapp_opt_in: false,
    version: 1,
    outstanding: "0",
    created_at: now,
  });
export const walkin = party(ids.walkin, "WALKIN", "Walk-in customer", "consumer", "0");
export const customer = party(ids.customer, "C00002", "Anand Medical Store", "retailer", "20000.00");

export const dashboard = conform("DashboardSummary", {
  from: "2026-11-29",
  to: "2026-12-28",
  net_sales: "1948203.50",
  previous_net_sales: "1810000.00",
  invoice_count: 42,
  orders_pending_approval: 3,
  receivables: "411835.00",
  overdue_receivables: "12000.00",
  payables: "9300.00",
  collections: "158158.50",
  low_stock_count: 2,
  expiring_batch_count: 1,
  sales_by_day: [
    { date: "2026-12-27", net_sales: "948203.50", invoice_count: 20 },
    { date: "2026-12-28", net_sales: "1000000.00", invoice_count: 22 },
  ],
  sales_by_channel: [{ channel: "distributor", net_sales: "1948203.50", invoice_count: 42 }],
  top_products: [],
});

// ₹299 including 5% GST, for the quantities these scenarios use.
const AMOUNTS = {
  1: { taxable: "284.76", half: "7.12", total: "299.00" },
  2: { taxable: "569.52", half: "14.24", total: "598.00" },
};
const totals = (a) => ({
  subtotal: a.total,
  discount_total: "0",
  taxable_total: a.taxable,
  cgst_total: a.half,
  sgst_total: a.half,
  igst_total: "0",
  round_off: "0",
  grand_total: a.total,
});
const amounts = (quantity) => {
  const a = AMOUNTS[Number(quantity)];
  if (!a) throw new Error(`no amounts for quantity ${quantity}`);
  return a;
};
const line = (quantity) => {
  const a = amounts(quantity);
  return {
    quantity,
    unit_price: "299.0000",
    price_includes_tax: true,
    discount_percent: "0",
    gst_rate: "5.000",
    discount: "0",
    taxable: a.taxable,
    cgst: a.half,
    sgst: a.half,
    igst: "0",
    line_total: a.total,
  };
};

export const quote = (quantity) =>
  conform("Quote", {
    lines: [
      { variant_id: ids.variant, name: variant.name, price_source: "base", available: "186.000", ...line(quantity) },
    ],
    totals: totals(amounts(quantity)),
    place_of_supply: "24",
    credit_available: "20000.00",
  });

export const order = (id, quantity) =>
  conform("Order", {
    id,
    order_no: "ORD/26-27/000007",
    channel: "retail",
    customer_id: customer.id,
    customer_name: customer.name,
    warehouse_id: warehouse.id,
    warehouse_name: warehouse.name,
    status: "pending_approval",
    place_of_supply: "24",
    totals: totals(amounts(quantity)),
    notes: null,
    external_ref: null,
    cancel_reason: null,
    ordered_at: now,
    created_by_name: "Meera Shah",
    approved_at: null,
    invoice_id: null,
    invoice_no: null,
    shipment: null,
    items: [
      {
        id: uuid(9),
        line_no: 1,
        variant_id: ids.variant,
        sku: variant.sku,
        description: variant.name,
        hsn_code: variant.hsn_code,
        ...line(quantity),
      },
    ],
  });

export const sale = (id, quantity) => {
  const seller = { name: "Vaidya Herbals", gstin: null, state_code: "24", address: "14 Ring Road, Surat" };
  return conform("PosSaleResult", {
    order_id: id,
    warnings: [],
    invoice: {
      id,
      invoice_no: "POS/26-27/000005",
      order_id: id,
      customer_id: walkin.id,
      seller,
      buyer: { name: walkin.name, gstin: null, state_code: "24", address: null },
      place_of_supply: "24",
      invoice_date: "2026-12-28",
      due_date: "2026-12-28",
      totals: totals(amounts(quantity)),
      amount_settled: amounts(quantity).total,
      amount_due: "0",
      payment_status: "paid",
      created_at: now,
      credit_notes: [],
      items: [
        {
          id: uuid(10),
          line_no: 1,
          variant_id: ids.variant,
          sku: variant.sku,
          description: variant.name,
          hsn_code: variant.hsn_code,
          batch_id: null,
          batch_no: "ASH2601",
          expiry_date: "2027-02-28",
          returned_qty: "0",
          ...line(quantity),
        },
      ],
    },
  });
};
