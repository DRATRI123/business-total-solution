// Drives the built app in Chromium with the network mocked at the contract level.
// Run `pnpm build` first. SMOKE_SHOTS=<dir> also saves screenshots.
import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";
import { preview } from "vite";
import * as fx from "./fixtures.mjs";

const root = fileURLToPath(new URL("..", import.meta.url));
assert(existsSync(`${root}/dist/index.html`), "no build found, run `pnpm build` first");
const server = await preview({ root, preview: { port: 0, host: "127.0.0.1", proxy: {} }, logLevel: "warn" });
const base = server.resolvedUrls.local[0].replace(/\/$/, "");

const PINNED = "/opt/pw-browsers/chromium";
const browser = await chromium
  .launch()
  .catch(() => chromium.launch({ executablePath: process.env.CHROMIUM_PATH ?? PINNED }));

const page_ = (items) => ({ items, total: items.length, page: 1, per_page: 50 });
const failed = [];

async function scenario(name, { role = "Owner", permissions = ["*"], context = {}, dark = false }, run) {
  const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 }, locale: "en-IN", ...context });
  if (dark) await ctx.addInitScript(() => localStorage.setItem("bos-theme", "dark"));
  const page = await ctx.newPage();
  page.setDefaultTimeout(8000);
  const calls = [];
  const problems = [];
  let orderAttempts = 0;
  let last;
  page.on("pageerror", (e) => problems.push(`page error: ${e.message}`));
  page.on("console", (m) => {
    if (m.type() === "error" && !m.text().startsWith("Failed to load resource")) problems.push(m.text());
  });
  await page.route(/\/api\//, (route) =>
    answer(route).catch((e) => {
      problems.push(e.message);
      return route.abort();
    }),
  );
  async function answer(route) {
    const req = route.request();
    const url = new URL(req.url());
    const body = req.postDataJSON();
    const key = `${req.method()} ${url.pathname.replace("/api/v1", "")}`;
    calls.push({ key, body, headers: req.headers() });
    const send = (json, status = 200) => route.fulfill({ status, json });
    const error = (status, code, message) => send({ error: { code, message } }, status);
    const search = (items) => {
      const q = (url.searchParams.get("q") ?? "").toLowerCase();
      return send(page_(items.filter((i) => JSON.stringify(i).toLowerCase().includes(q))));
    };
    switch (key) {
      case "POST /auth/refresh":
        return error(401, "UNAUTHORIZED", "authentication required");
      case "POST /auth/login":
        if (body.password !== "right password") return error(401, "INVALID_CREDENTIALS", "wrong email or password");
        return send(
          fx.conform("SessionResponse", {
            access_token: "token",
            expires_at: new Date(Date.now() + 9e5).toISOString(),
            me: fx.me(role, permissions),
          }),
        );
      case "GET /reports/dashboard":
        return send(fx.dashboard);
      case "GET /warehouses":
        return send([fx.warehouse]);
      case "GET /catalog":
        return search([fx.variant]);
      case "GET /customers":
        return search([fx.customer, fx.walkin]);
      case "POST /orders/quote":
        return send(fx.quote(body.items[0].quantity));
      case "POST /orders":
        fx.conform("OrderInput", body);
        // The first answer is lost on the way.
        if (++orderAttempts === 1) return route.abort("connectionreset");
        last = fx.order(body.id, body.items[0].quantity);
        return send(last, 201);
      case "POST /pos/sales":
        fx.conform("PosSaleInput", body);
        return send(fx.sale(body.id, body.items[0].quantity), 201);
      default:
        if (last && key === `GET /orders/${last.id}`) return send(last);
        if (key.startsWith("GET /orders") || key.startsWith("GET /products")) return send(page_([]));
        problems.push(`no mock for ${key}`);
        return error(404, "NOT_FOUND", "not mocked");
    }
  }
  const field = (label) => page.getByLabel(new RegExp(`^${label}`)).first();
  const signIn = async (password = "right password") => {
    await field("Email").fill("user@example.test");
    await field("Password").fill(password);
    await page.getByRole("button", { name: "Sign in" }).click();
  };
  const fits = async () =>
    assert(
      await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth),
      `${page.url()} scrolls sideways`,
    );
  try {
    await page.goto(base);
    await run({ page, calls, field, signIn, fits });
    assert.deepEqual(problems, []);
    console.log(`ok    ${name}`);
  } catch (e) {
    failed.push(name);
    console.error(`FAIL  ${name}\n${e.stack}\n${problems.join("\n")}`);
  }
  if (process.env.SMOKE_SHOTS)
    await page.screenshot({ path: `${process.env.SMOKE_SHOTS}/${name.replace(/\W+/g, "-")}.png` });
  await ctx.close();
}

await scenario("sign in and dashboard", {}, async ({ page, signIn }) => {
  await signIn("wrong password");
  await page.getByRole("alert").first().waitFor();
  await signIn();
  await page.waitForURL("**/dashboard");
  await page.getByText("₹19,48,203.50").first().waitFor();
});

await scenario("an order survives a lost answer", {}, async ({ page, signIn, calls }) => {
  await signIn();
  await page.waitForURL("**/dashboard");
  await page.keyboard.press("Control+k");
  await page.getByRole("dialog").waitFor();
  await page.keyboard.type("new order");
  await page
    .getByRole("option", { name: /New order/ })
    .first()
    .click();
  await page.waitForURL("**/orders/new");
  await page.getByText("Choose a customer", { exact: true }).click();
  await page.keyboard.type("Anand");
  await page.keyboard.press("Enter");
  await page.getByText("Add a product by name, SKU or barcode").click();
  await page.keyboard.type("ASH-60");
  await page.keyboard.press("Enter");
  await page
    .getByLabel(/^Quantity/)
    .first()
    .fill("2");
  await page.getByText("₹598.00").first().waitFor();
  const create = page.getByRole("button", { name: "Create order" });
  await create.click();
  await page.getByRole("alert").first().waitFor();
  await create.click();
  await page.getByRole("heading", { name: "ORD/26-27/000007" }).waitFor();
  await page.getByRole("button", { name: "Approve" }).waitFor();
  const sent = calls.filter((c) => c.key === "POST /orders");
  assert.equal(sent.length, 2);
  assert.deepEqual(sent[1].body, sent[0].body);
  assert.equal(sent[0].body.items[0].quantity, "2");
  assert.equal(sent[0].headers.authorization, "Bearer token");
});

const cashier = { role: "Cashier", permissions: ["pos.sell", "products.read", "customers.read", "inventory.read"] };
await scenario("a cashier sells for cash", cashier, async ({ page, signIn, calls }) => {
  await signIn();
  await page.waitForURL("**/pos");
  const nav = page.getByRole("navigation").first();
  assert.equal(await nav.getByRole("link", { name: "Settings" }).count(), 0);
  assert.equal(await nav.getByRole("link", { name: "Payments" }).count(), 0);
  await page.getByLabel("Scan or search").fill("8901234500017");
  await page.keyboard.press("Enter");
  await page.getByText("₹299.00").first().waitFor();
  await page.keyboard.press("F8");
  await page.keyboard.type("500");
  await page.getByText("₹201.00").first().waitFor();
  await page.keyboard.press("F9");
  await page.getByText("POS/26-27/000005").first().waitFor();
  const [sold, ...more] = calls.filter((c) => c.key === "POST /pos/sales");
  assert.equal(more.length, 0);
  assert.deepEqual(sold.body.tenders, [{ method: "cash", amount: "299.00", reference: null }]);
  await page.goto(`${base}/settings/users`);
  await signIn();
  await page.getByText("You do not have access to this page").waitFor();
});

const phone = { viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true };
await scenario("phone width in the dark theme", { context: phone, dark: true }, async ({ page, signIn, fits }) => {
  await fits();
  await signIn();
  await page.waitForURL("**/dashboard");
  await page.getByText("₹19,48,203.50").first().waitFor();
  await fits();
  await page.getByRole("button", { name: /menu/i }).first().click();
  await page.getByRole("link", { name: "Counter sale" }).click();
  await page.getByLabel("Scan or search").waitFor();
  await fits();
});

await browser.close();
await new Promise((done) => server.httpServer.close(done));
if (failed.length) process.exitCode = 1;
