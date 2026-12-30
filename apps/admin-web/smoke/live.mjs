// Walks the main workflows of a running system in Chromium, in a business it registers itself.
// Needs the core API with ALLOW_SIGNUP=true, the marketing API and its worker, and this app in front of them:
//   APP_URL=http://localhost:5173 node smoke/live.mjs [phone]
// SMOKE_SHOTS=<dir> also saves screenshots.
import assert from "node:assert/strict";
import { chromium } from "playwright";

const base = process.env.APP_URL ?? "http://localhost:5173";
const phone = process.argv[2] === "phone";
const shots = process.env.SMOKE_SHOTS;
const email = `owner-${Date.now()}@example.test`;
const password = "correct horse battery";

/** A made-up GSTIN with a valid check digit. */
function gstin(state) {
  const chars = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
  const body = `${state}AAAAV0000A1Z`;
  const sum = [...body].reduce((total, c, i) => {
    const n = chars.indexOf(c) * (i % 2 ? 2 : 1);
    return total + Math.floor(n / 36) + (n % 36);
  }, 0);
  return body + chars[(36 - (sum % 36)) % 36];
}

const browser = await chromium
  .launch()
  .catch(() => chromium.launch({ executablePath: process.env.CHROMIUM_PATH ?? "/opt/pw-browsers/chromium" }));
const context = await browser.newContext({
  locale: "en-IN",
  ...(phone
    ? { viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true }
    : { viewport: { width: 1360, height: 860 } }),
});
const page = await context.newPage();
page.setDefaultTimeout(10_000);

const problems = [];
let expected = [];
const watch = (p) => {
  p.on("pageerror", (e) => problems.push(`page error: ${e.message}`));
  p.on("console", (m) => {
    if (m.type() === "error" && !m.text().startsWith("Failed to load resource")) problems.push(m.text());
  });
  p.on("response", (r) => {
    if (r.status() < 400) return;
    const seen = `${r.status()} ${r.request().method()} ${new URL(r.url()).pathname.replace("/api/v1", "")}`;
    const at = expected.findIndex((e) => e.test(seen));
    if (at >= 0) expected.splice(at, 1);
    else problems.push(seen);
  });
};
watch(page);

const dialog = page.getByRole("dialog").or(page.getByRole("alertdialog"));
const field = (label, scope = page) => scope.getByLabel(new RegExp(`^${label}(\\s*\\*)?$`)).first();
const fill = (label, value, scope) => field(label, scope).fill(value);
const choose = (label, value, scope) => field(label, scope).selectOption(value);
const press = (name, scope = page) =>
  scope
    .getByRole("button", { name, exact: typeof name === "string" })
    .first()
    .click();
const said = (text) => page.locator("[data-sonner-toast]", { hasText: text }).first().waitFor();
const sees = (text, scope = page.locator("main")) => scope.getByText(text).filter({ visible: true }).first().waitFor();
const pick = async (trigger, text, scope = page) => {
  await scope.locator("button", { hasText: trigger }).first().click();
  await page.locator("[cmdk-input]").last().waitFor();
  await page.keyboard.type(text);
  await page.keyboard.press("Enter");
  await page.locator("[cmdk-input]").waitFor({ state: "detached" });
};
const open = async (path) => {
  await page.goto(base + path);
  await page.locator("h1").first().waitFor();
  await page.waitForLoadState("networkidle");
};
const openRow = async (list, name) => {
  await open(list);
  await page.locator("main tbody").getByRole("link", { name }).first().click();
  await page.locator("h1", { hasText: name }).waitFor();
  await page.waitForLoadState("networkidle");
};
/** The figure under a label in a band of figures. */
const figure = async (label) =>
  (
    await page
      .locator("dl > div", { has: page.locator("dt", { hasText: new RegExp(`^${label}$`) }) })
      .first()
      .innerText()
  )
    .split("\n")
    .find((l) => l.startsWith("₹") || l.startsWith("-₹") || l.startsWith("−₹"));

let failures = 0;
async function step(name, run) {
  expected = [];
  problems.length = 0;
  try {
    await run();
    await page.waitForLoadState("networkidle");
    assert.deepEqual(problems, []);
    assert.deepEqual(expected.map(String), [], "these refusals did not happen");
    const wide = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
    assert(wide <= 0, `${page.url()} scrolls sideways by ${wide}px`);
    console.log(`ok    ${name}`);
  } catch (e) {
    failures++;
    console.error(`FAIL  ${name} at ${page.url()}\n      ${e.message.split("\n").slice(0, 8).join("\n      ")}`);
    if (problems.length) console.error(`      ${problems.join("\n      ")}`);
  }
  if (shots)
    await page.screenshot({
      path: `${shots}/${phone ? "phone" : "desk"}-${name.replace(/\W+/g, "-")}.png`,
      fullPage: true,
    });
}

/** The page refetches after a write, so wait for the figure; a wrong one still fails. */
async function figureIs(label, value) {
  const until = Date.now() + 5_000;
  while ((await figure(label)) !== value && Date.now() < until) await page.waitForTimeout(100);
  assert.equal(await figure(label), value);
}

await step("register", async () => {
  expected = [/^401 POST \/auth\/refresh/];
  await page.goto(`${base}/register`);
  await fill("Business name", "Live Smoke Herbals");
  await choose("State", "24");
  await fill("GSTIN", gstin("24"));
  await fill("Your name", "Meera Shah");
  await fill("Email", email);
  await fill("Password", password);
  await press("Register");
  await page.waitForURL("**/dashboard");
});

await step("products and channel prices", async () => {
  for (const [name, sku, price, cost] of [
    ["Ashwagandha", "ASH", "299", "110"],
    ["Triphala", "TRI", "105", "38"],
  ]) {
    await open("/products/new");
    await fill("Name", name);
    await fill("HSN code", "30049011");
    await fill("GST rate \\(%\\)", "5");
    await fill("SKU", sku);
    await fill("Barcode", `${sku}0001`);
    await fill("Sale price", price);
    await fill("Purchase price", cost);
    await press("Create product");
    await said("Product created");
  }
  await open("/price-lists");
  await press("New price list");
  await fill("Name", "Distributor rates", dialog);
  await choose("Default for channel", "distributor", dialog);
  await press("Create price list", dialog);
  await page.locator("h1", { hasText: "Distributor rates" }).waitFor();
  await pick("Add a product", "ASH");
  await page.getByLabel(/^Price for/).fill("210");
  await press("Save prices");
  await said("rices saved");
});

await step("customers and supplier", async () => {
  for (const [name, type, state, limit] of [
    ["Shree Distributors", "distributor", "27", "50000"],
    ["Anand Medical", "retailer", "24", "2000"],
  ]) {
    await open("/customers");
    await press("New customer");
    await fill("Name", name, dialog);
    await choose("Type", type, dialog);
    await fill("Email", "buyer@example.test", dialog.locator("form"));
    await choose("State", state, dialog);
    await fill("Credit limit", limit, dialog);
    await dialog.getByRole("checkbox", { name: "Email" }).click();
    await press("Create customer", dialog);
    await said("Customer created");
  }
  await open("/suppliers");
  await press("New supplier");
  await fill("Name", "Rasayan Works", dialog);
  await choose("State", "24", dialog);
  await press("Create supplier", dialog);
  await said("Supplier created");
});

await step("purchase, receive and pay the supplier", async () => {
  await open("/purchases/new");
  await pick("Choose a supplier", "Rasayan");
  await pick("Add a product", "ASH");
  await page.locator('[name="items.0.quantity"]').fill("100");
  await press("Create purchase order");
  await said("Purchase order");
  await page.getByRole("link", { name: "Receive goods" }).click();
  await fill("Bill number", "RW/1188");
  await page.locator('[name="items.0.batch_no"]').fill("ASH2610");
  await page.locator('[name="items.0.expiry_date"]').fill("2028-09-30");
  await press("Receive goods");
  await said("Goods received");
  await openRow("/suppliers", "Rasayan Works");
  await figureIs("We owe", "₹11,000.00");
  await press("Pay supplier");
  await fill("Amount", "3000", dialog);
  await press("Record payment to supplier", dialog);
  await said("Supplier paid");
  await sees("₹8,000.00");
});

await step("opening stock", async () => {
  await open("/stock/adjust?opening=1");
  await pick("Add a product", "TRI");
  await page.locator('[name="lines.0.batch_no"]').fill("TRI2611");
  await page.locator('[name="lines.0.expiry_date"]').fill("2028-10-31");
  await page.locator('[name="lines.0.quantity"]').fill("50");
  await press("Record opening stock");
  await said("Stock updated");
});

const order = async (customer, sku, quantity) => {
  await open("/orders/new");
  await pick("Choose a customer", customer);
  await pick("Add a product", sku);
  await page.getByLabel(/^Quantity of/).fill(quantity);
};
const toInvoice = async () => {
  await press("Approve");
  await press("Approve order", dialog);
  await press("Create invoice");
  await press("Create invoice", page.getByRole("alertdialog"));
  await page.waitForURL(/\/invoices\/[0-9a-f-]+$/);
  await page.locator("h1", { hasText: "INV/" }).waitFor();
};

await step("order at the channel price, invoice, dispatch, overpay", async () => {
  await order("Shree", "ASH", "10");
  // 10 x ₹210 plus 5% IGST.
  await sees("₹2,205.00");
  await sees("IGST");
  await press("Create order");
  await said("created");
  await toInvoice();
  await page.getByRole("link", { name: "Order", exact: true }).click();
  await press("Dispatch");
  await fill("Carrier", "Gati", dialog);
  await press("Dispatch order", dialog);
  await page.getByRole("button", { name: "Mark delivered" }).waitFor();
  await page.getByRole("link", { name: "Open invoice" }).click();
  await press("Record payment");
  await fill("Amount", "3000", dialog);
  await sees("₹795.00 more than is due", dialog);
  await press("Record payment", dialog);
  await said("Payment recorded");
  await figureIs("Amount due", "₹0.00");
});

await step("advance on the customer, refund capped", async () => {
  await openRow("/customers", "Shree Distributors");
  await sees("₹795.00 in advance");
  await press("Refund");
  await fill("Amount", "795.01", dialog);
  await press("Record refund", dialog);
  await sees("At most ₹795.00 can be refunded", dialog);
  await fill("Amount", "95", dialog);
  await press("Record refund", dialog);
  await said("Refund recorded");
  await sees("₹700.00 in advance");
});

await step("aging and dashboard with a customer in credit", async () => {
  await open("/reports/aging");
  await sees("Customers have paid ahead");
  await sees(/^[-−]₹700\.00$/);
  await sees("paid ahead");
  await open("/dashboard");
});

await step("use the advance on a new invoice", async () => {
  await order("Shree", "ASH", "4");
  await sees("₹882.00");
  await press("Create order");
  await said("created");
  await toInvoice();
  await sees("The customer has ₹700.00 in advance");
  await press("Use ₹700.00 for this invoice");
  await said("₹700.00 of the advance used");
  await figureIs("Amount due", "₹182.00");
});

await step("return splits between the invoice and the advance", async () => {
  await press("Return goods");
  await page.getByLabel(/^Returned quantity of/).fill("1");
  await fill("Reason", "Damaged seal", dialog);
  await press("Create credit note", dialog);
  await said("added to the customer's advance");
  await figureIs("Amount due", "₹0.00");
  await open("/credit-notes");
  await sees(/to advance$/);
  await openRow("/customers", "Shree Distributors");
  await sees(/in advance$/);
});

await step("use the advance by choosing invoices", async () => {
  await order("Shree", "ASH", "1");
  await press("Create order");
  await said("created");
  await toInvoice();
  await openRow("/customers", "Shree Distributors");
  await press("Use advance");
  await choose("Use the advance for", "chosen", dialog);
  await dialog.getByRole("checkbox").first().click();
  await dialog.locator("input[inputmode]").fill("9999");
  await press("Use advance", dialog);
  await sees("The invoices add up to more than the advance.", dialog);
  await dialog.locator("input[inputmode]").fill("10");
  await press("Use advance", dialog);
  await said("₹10.00 used");
  await open("/payments");
  await sees("paid out");
});

await step("a warehouse in another state needs its GSTIN", async () => {
  await open("/warehouses");
  await press("New warehouse");
  await fill("Name", "Mumbai depot", dialog);
  await fill("Code", "MUM", dialog);
  await choose("State", "27", dialog);
  await press("Create warehouse", dialog);
  await said("Warehouse created");
  await sees("Needs its GSTIN before you can sell from it");
  await order("Shree", "ASH", "1");
  expected = [/^409 POST \/orders\/quote/];
  await choose("Ship from", { label: "Mumbai depot" });
  await sees(/needs its own GSTIN/);
  // The quote is asked for again once the warehouse is registered.
  await open("/warehouses");
  await press("Edit Mumbai depot");
  await fill("GSTIN", gstin("24"), dialog);
  await press("Save warehouse", dialog);
  await sees("Must start with the state's code, 27", dialog);
  await fill("GSTIN", gstin("27"), dialog);
  await press("Save warehouse", dialog);
  await said("Warehouse saved");
  await sees(gstin("27"));
  await order("Shree", "ASH", "1");
  await choose("Ship from", { label: "Mumbai depot" });
  await sees("CGST");
  await open("/stock/transfer");
  await choose("From", { label: "Main warehouse" });
  await sees(/Only warehouses in the same state/);
  assert.equal(await field("To").locator("option", { hasText: "Mumbai depot" }).count(), 0);
});

await step("counter: cash with change, split, credit", async () => {
  await open("/pos");
  const scan = async (code) => {
    await field("Scan or search").fill(code);
    await page.keyboard.press("Enter");
    await sees("₹105.00");
  };
  await scan("TRI0001");
  await page.reload();
  await sees("Triphala");
  await page.keyboard.press("F8");
  await page.keyboard.type("500");
  await sees("₹395.00");
  await page.keyboard.press("F9");
  await sees(/POS\/\d\d-\d\d\/000001/);
  await press("Next customer");
  await scan("TRI0001");
  await press("Split payment");
  await page.locator("fieldset input").first().fill("50");
  await press(/^₹55\.00 by UPI/);
  await press("Complete sale");
  await sees(/POS\/\d\d-\d\d\/000002/);
  await press("Next customer");
  await scan("TRI0001");
  await pick("Walk-in customer", "Anand");
  await press(/on credit/);
  await sees(/POS\/\d\d-\d\d\/000003/);
  await press("Next customer");
});

await step("sync issue and till settings", async () => {
  const call = async (path, data, token) => {
    const r = await context.request.post(`${base}/api/v1${path}`, {
      data,
      headers: { "x-client-type": "native", ...(token && { authorization: `Bearer ${token}` }) },
    });
    assert(r.ok(), `${path} answered ${r.status()} ${await r.text()}`);
    return r.json();
  };
  const { access_token } = await call("/auth/login", { email, password });
  const till = await call("/sync/devices", { name: "Front counter", warehouse_id: null }, access_token);
  const pushed = await call(
    "/sync/push",
    {
      device_id: till.id,
      mutations: [
        {
          id: crypto.randomUUID(),
          kind: "visit.create",
          created_at: new Date().toISOString(),
          payload: {
            id: crypto.randomUUID(),
            customer_id: crypto.randomUUID(),
            visited_at: new Date().toISOString(),
            purpose: "",
          },
        },
      ],
    },
    access_token,
  );
  assert.equal(pushed.results[0].status, "rejected");
  await open("/settings/sync");
  await press("Resolve");
  await fill("How was it solved\\?", "Logged again by hand", dialog);
  await press("Mark as resolved", dialog);
  await said("Marked as resolved");
  await press("Edit Front counter");
  await fill("Name", "Main till", dialog);
  await choose("Sells from", { label: "Main warehouse" }, dialog);
  await dialog.getByRole("checkbox", { name: "Active" }).click();
  await sees(/will be refused until it is active again/, dialog);
  await press("Save till", dialog);
  await said("Till saved");
  await sees("Main till");
  await sees("Inactive");
});

await step("visit and sandbox campaign", async () => {
  await open("/visits");
  await press("Log a visit");
  await pick("Choose a customer", "Anand", dialog);
  await fill("Purpose", "Collection", dialog);
  await press("Log visit", dialog);
  await said("Visit logged");
  await open("/marketing/segments");
  await press("New segment");
  await fill("Name", "Maharashtra", dialog);
  await dialog.locator("select").nth(0).selectOption("state_code");
  await dialog.locator("select").nth(2).selectOption("27");
  await sees("customer matches", dialog);
  await press("Create segment", dialog);
  await said("Segment created");
  await open("/marketing");
  await press("New campaign");
  await fill("Name", "Offer", dialog);
  await choose("Send to", { label: "Maharashtra" }, dialog);
  await fill("Subject", "For {{name}}", dialog);
  await fill("Message", "Hello {{name}}", dialog);
  await press("Create draft", dialog);
  await said("Draft created");
  await press("Send or schedule");
  await press("Simulate campaign", dialog);
  await said("sandbox");
  await page.getByText("nothing was sent").first().waitFor({ timeout: 45_000 });
});

await step("reports", async () => {
  await open("/reports/gst");
  const saved = page.waitForEvent("download");
  await press("Export CSV");
  assert.match((await saved).suggestedFilename(), /\.csv$/);
  await open("/reports/trial-balance");
  const total = page.locator("main tfoot tr").first();
  const [debit, credit] = (await total.innerText()).match(/₹[\d,.]+/g);
  assert.equal(debit, credit);
});

await step("close the books", async () => {
  const day = new Date(Date.now() - 40 * 86_400_000).toISOString().slice(0, 10);
  await press("Change closing date");
  await fill("Closed up to", day, dialog);
  await press("Save closing date", dialog);
  await page.getByText(/^Books are closed up to /).waitFor();
});

await step("a cashier sees only their work", async () => {
  await open("/settings/users");
  await press("New user");
  await fill("Full name", "Ravi Patel", dialog);
  await fill("Email", `cashier-${email}`, dialog);
  await choose("Role", { label: "Cashier" }, dialog);
  await fill("Password", "cashier password 1", dialog);
  await press("Create user", dialog);
  await said("User created");
  await context.clearCookies();
  expected = [/^401 POST \/auth\/refresh/];
  await page.goto(`${base}/login`);
  await fill("Email", `cashier-${email}`);
  await fill("Password", "cashier password 1");
  await press("Sign in");
  await page.waitForURL("**/pos");
  await page.goto(`${base}/settings/users`);
  await sees("You do not have access to this page", page);
});

await browser.close();
if (failures) {
  console.error(`${failures} failed`);
  process.exitCode = 1;
}
