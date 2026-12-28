import { grants, type Permission } from "@businessos/api-client";
import { describe, expect, it } from "vitest";
import { safeNext } from "../routes/auth";
import { lineProblem, type Line } from "../routes/order-form";
import { orderActions } from "../routes/orders";
import { checkAllocations } from "../routes/payment-dialog";
import { homeFor } from "../shell/nav";
import { sentence } from "./api";
import { campaignSchema } from "./campaign";
import { hsnSummary } from "./invoice";
import { ruleProblem, toDraft, toRules } from "./segments";

const as =
  (...held: string[]) =>
  (...any: Permission[]) =>
    any.some((p) => grants(held, p));

describe("permissions", () => {
  const order = { status: "pending_approval", created_by_name: "Ravi" } as const;

  it("offers only the actions the user holds, in the state that allows them", () => {
    expect(orderActions(order, as("orders.approve"), "Meera")).toEqual(["approve", "cancel"]);
    expect(orderActions({ ...order, status: "approved" }, as("*"), "Meera")).toEqual(["invoice", "cancel"]);
    expect(orderActions({ ...order, status: "invoiced" }, as("*"), "Meera")).toEqual(["dispatch"]);
    expect(orderActions({ ...order, status: "delivered" }, as("*"), "Meera")).toEqual([]);
  });

  it("lets a representative cancel only their own waiting order", () => {
    const mr = as("orders.create", "orders.read_all");
    expect(orderActions(order, mr, "Ravi")).toEqual(["cancel"]);
    expect(orderActions(order, mr, "Someone else")).toEqual([]);
    expect(orderActions({ ...order, status: "approved" }, mr, "Ravi")).toEqual([]);
  });

  it("opens the first page the user may see", () => {
    expect(homeFor(as("*"))).toBe("/dashboard");
    expect(homeFor(as("pos.sell", "products.read"))).toBe("/pos");
    expect(homeFor(as())).toBeNull();
  });
});

it("only returns to pages of this app after sign-in", () => {
  expect(safeNext("/orders?q=1")).toBe("/orders?q=1");
  for (const bad of ["https://evil.example", "//evil.example", "/\\evil.example", "javascript:alert(1)", "", null])
    expect(safeNext(bad)).toBe("/");
});

it("checks an order line without floating point", () => {
  const line = { quantity: "1.125", price: null, discount: "" } as Line;
  expect(lineProblem(line)).toEqual({});
  expect(lineProblem({ ...line, quantity: "1.1255" })).toEqual({ quantity: "At most 3 decimals" });
  expect(lineProblem({ ...line, quantity: "0", price: "x", discount: "101" })).toEqual({
    quantity: "Enter a quantity",
    price: "Enter a price",
    discount: "0 to 100",
  });
});

it("turns server field paths into words", () => {
  expect(sentence("items[0].unit_price: is required for an offline bill")).toBe(
    "Line 1, unit price is required for an offline bill.",
  );
  expect(sentence("purpose is required")).toBe("Purpose is required.");
  expect(sentence("Brass kharal Medium: short by 9")).toBe("Brass kharal Medium: short by 9.");
});

it("keeps chosen invoices within the money there is", () => {
  expect(checkAllocations({ a: "10.10", b: "20.20" }, "30.30", "advance")).toEqual([
    { invoice_id: "a", amount: "10.10" },
    { invoice_id: "b", amount: "20.20" },
  ]);
  expect(checkAllocations({ a: "30.31" }, "30.30", "advance")).toMatch(/more than the advance/);
  expect(checkAllocations({ a: "0" }, "30", "payment")).toMatch(/Enter an amount/);
});

it("groups the tax table by HSN and rate", () => {
  const row = { hsn_code: "3004", gst_rate: "5.00", taxable: "0.10", cgst: "0.01", sgst: "0.01", igst: "0" };
  expect(hsnSummary([row, { ...row, gst_rate: "5", taxable: "0.20" }, { ...row, gst_rate: "12" }])).toEqual([
    { hsn: "3004", rate: "5", taxable: "0.30", cgst: "0.02", sgst: "0.02", igst: "0.00", tax: "0.04" },
    { hsn: "3004", rate: "12", taxable: "0.10", cgst: "0.01", sgst: "0.01", igst: "0.00", tax: "0.02" },
  ]);
});

describe("segments", () => {
  it("sends lists for `in`, numbers for counts and strings for money", () => {
    expect(
      toRules([
        { field: "state_code", op: "in", values: ["24", "27"] },
        { field: "order_count", op: "gte", values: [" 3 "] },
        { field: "total_spent", op: "lte", values: ["1000.50"] },
      ]),
    ).toEqual({
      all: [
        { field: "state_code", op: "in", value: ["24", "27"] },
        { field: "order_count", op: "gte", value: 3 },
        { field: "total_spent", op: "lte", value: "1000.50" },
      ],
    });
  });

  it("reopens saved rules and finds incomplete ones", () => {
    const rules = { all: [{ field: "state_code", op: "in", value: ["24"] } as const] };
    expect(toRules(toDraft({ all: [{ ...rules.all[0]!, value: ["24"] }] }))).toEqual(rules);
    expect(ruleProblem({ field: "state_code", op: "in", values: [] })).toBe("Choose at least one");
    expect(ruleProblem({ field: "order_count", op: "gte", values: ["1.5"] })).toBe("Enter a whole number");
    expect(ruleProblem({ field: "total_spent", op: "gte", values: ["-1"] })).toBe("Enter an amount");
  });
});

describe("campaigns", () => {
  const base = { name: "Offer", segment_id: "s", body: "Hello {{name}}" };
  const problem = (v: object) =>
    campaignSchema.safeParse({ ...base, ...v }).error?.issues.map((i) => `${i.path.join(".")}: ${i.message}`) ?? [];

  it("asks for the subject each channel needs", () => {
    expect(problem({ channel: "email", subject: "" })).toEqual(["subject: Required"]);
    expect(problem({ channel: "sms", subject: "" })).toEqual([]);
    expect(problem({ channel: "whatsapp", subject: "Diwali Offer" })[0]).toMatch(/Small letters/);
    expect(problem({ channel: "whatsapp", subject: "diwali_offer:en" })).toEqual([]);
  });

  it("finds unknown and unclosed variables", () => {
    expect(problem({ channel: "sms", subject: "", body: "Hi {{phone}}" })).toEqual([
      "body: There is no variable {{phone}}",
    ]);
    expect(problem({ channel: "sms", subject: "", body: "Hi {{name" })[0]).toMatch(/not closed/);
  });
});
