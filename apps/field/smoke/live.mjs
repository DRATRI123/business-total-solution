// The real app window (WebKitGTK), the real key store and the real server; run it through live.sh.
// The app reaches the server over a small proxy, so that the connection can be cut.
// SMOKE_SHOTS=<dir> saves screenshots.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { readFileSync, readdirSync, statSync } from "node:fs";
import net from "node:net";
import { join, resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

const target = resolve(import.meta.dirname, "../../../target/debug");
const shots = process.env.SMOKE_SHOTS;
const [SERVER, CABLE, DRIVER] = [18087, 18088, 18089];
const database = `field_smoke_${process.pid}`;
const pg = "postgres://businessos:businessos@localhost:5432";
const [email, password] = ["asha@example.test", "correct horse battery"];

const sql = (text, db = database) =>
  execFileSync("psql", [`${pg}/${db}`, "-v", "ON_ERROR_STOP=1", "-Atqc", text], { encoding: "utf8" }).trim();

// ---------------------------------------------------------------- server and cable
const children = [];
const run = (command, args, env = {}) => {
  const child = spawn(command, args, { env: { ...process.env, ...env }, stdio: ["ignore", "ignore", "inherit"] });
  children.push(child);
  return child;
};
const env = {
  DATABASE_URL: `${pg}/${database}`,
  JWT_SECRET: "smoke-secret-smoke-secret-smoke-secret",
  BIND_ADDR: `127.0.0.1:${SERVER}`,
  ALLOW_SIGNUP: "true",
  SECURE_COOKIES: "false",
  RUST_LOG: "warn",
};
let plugged = true;
const wires = new Set();
const cable = net.createServer((client) => {
  if (!plugged) return client.destroy();
  const server = net.connect(SERVER, "127.0.0.1");
  for (const [a, b] of [
    [client, server],
    [server, client],
  ]) {
    wires.add(a);
    a.pipe(b);
    a.on("error", () => {});
    a.on("close", () => {
      wires.delete(a);
      b.destroy();
    });
  }
});
const plug = (on) => {
  plugged = on;
  if (!on) for (const w of wires) w.destroy();
};

let token;
async function api(method, path, body) {
  const res = await fetch(`http://127.0.0.1:${SERVER}/api/v1${path}`, {
    method,
    headers: {
      "content-type": "application/json",
      "idempotency-key": crypto.randomUUID(),
      ...(token && { authorization: `Bearer ${token}` }),
    },
    body: body && JSON.stringify(body),
  });
  const text = await res.text();
  assert(res.ok, `${method} ${path}: ${res.status} ${text}`);
  return text ? JSON.parse(text) : null;
}
async function until(what, check, ms = 20_000) {
  const end = Date.now() + ms;
  let last;
  while (Date.now() < end) {
    try {
      const v = await check();
      if (v) return v;
    } catch (e) {
      last = e;
    }
    await sleep(100);
  }
  throw new Error(`timed out: ${what}${last ? ` (${last.message})` : ""}`);
}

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

// ---------------------------------------------------------------- the window, over WebDriver
let session;
async function wd(method, path, body) {
  const res = await fetch(`http://127.0.0.1:${DRIVER}${path}`, { method, body: body && JSON.stringify(body) });
  const { value } = await res.json();
  if (value?.error) throw new Error(`${value.error}: ${value.message}`);
  return value;
}
const inWindow = (method, path, body) => wd(method, `/session/${session}${path}`, body);
const js = (script, ...args) => inWindow("POST", "/execute/sync", { script, args });
const ELEMENT = "element-6066-11e4-a52e-4f735466cecf";

async function openApp() {
  const options = { "webkitgtk:browserOptions": { binary: join(target, "businessos-field"), args: [] } };
  const s = await wd("POST", "/session", { capabilities: { alwaysMatch: options } });
  session = s.sessionId;
}
async function closeApp() {
  await inWindow("DELETE", "");
  session = undefined;
}
const FIND = {
  field: `const l = [...document.querySelectorAll("label")].findLast(l => l.textContent.replace(/ \\*$/, "") === arguments[0]);
    return l && document.getElementById(l.htmlFor)`,
  button: `const seen = e => e.checkVisibility();
    return [...document.querySelectorAll("button,a,[role=menuitem]")].filter(seen).findLast(b =>
      (b.getAttribute("aria-label") ?? b.textContent).trim() === arguments[0])`,
};
const find = (how, name) => until(`${how} "${name}"`, () => js(FIND[how], name));
const click = async (e) => inWindow("POST", `/element/${(await e)[ELEMENT]}/click`, {});
const press = (name) => click(find("button", name));
const keys = async (text) => {
  const actions = [...text].flatMap((value) => [
    { type: "keyDown", value },
    { type: "keyUp", value },
  ]);
  await inWindow("POST", "/actions", { actions: [{ type: "key", id: "keyboard", actions }] });
};
const KEY = { Enter: "\uE007", F2: "\uE032", F8: "\uE038", F9: "\uE039" };
async function fill(name, text) {
  const e = await find("field", name);
  await js("arguments[0].focus(); arguments[0].select()", e);
  await keys(text);
}
async function pick(name, text) {
  await click(find("field", name));
  await until("picker", () => js("return document.querySelector('[cmdk-input]') === document.activeElement"));
  await keys(text);
  await until("one match", () => js("return document.querySelectorAll('[cmdk-item]').length === 1"));
  await keys(KEY.Enter);
}
const text = () => js("return document.body.innerText");
const sees = (what) => until(`text "${what}"`, async () => (await text()).includes(what));
const gone = (what) => until(`no text "${what}"`, async () => !(await text()).includes(what));
const go = (hash) => js("location.hash = arguments[0]", hash);
const size = (width, height) => inWindow("POST", "/window/rect", { width, height, x: 0, y: 0 });
async function shot(name) {
  if (!shots) return;
  await sleep(300);
  execFileSync("import", ["-window", "root", `${shots}/${name}.png`]);
}

let failures = 0;
async function step(name, run) {
  if (failures) return;
  try {
    await run();
    console.log(`ok    ${name}`);
  } catch (e) {
    failures++;
    console.error(`FAIL  ${name}\n      ${e.stack}\n      ${session ? await text().catch(() => "") : ""}`);
    await shot("failure").catch(() => {});
  }
}

// ----------------------------------------------------------------
const made = {};
try {
  sql(`CREATE DATABASE ${database}`, "postgres");
  execFileSync(join(target, "businessos-server"), ["migrate"], { env: { ...process.env, ...env } });
  run(join(target, "businessos-server"), ["serve"], env);
  cable.listen(CABLE, "127.0.0.1");
  run("WebKitWebDriver", [`--port=${DRIVER}`]);
  await until("driver", () => wd("GET", "/status"));

  await step("a business with stock, a distributor and a chemist", async () => {
    const register = {
      organization_name: "Smoke Herbals",
      state_code: "24",
      gstin: gstin("24"),
      full_name: "Asha Patel",
      email,
      password,
    };
    token = (await until("server", () => api("POST", "/auth/register", register))).access_token;
    const [warehouse] = await api("GET", "/warehouses");
    for (const [name, sku, price, stock] of [
      ["Ashwagandha 60 capsules", "ASH", "299", "2"],
      ["Triphala 100 g", "TRI", "105", "50"],
    ]) {
      const variant = { sku, barcode: `${sku}0001`, name: "", sale_price: price, sale_price_includes_tax: true };
      const product = await api("POST", "/products", {
        name,
        hsn_code: "30049011",
        gst_rate: "5",
        unit: "pcs",
        track_batches: false,
        is_active: true,
        variants: [{ ...variant, mrp: price, purchase_price: "60", reorder_level: "0", is_active: true }],
      });
      made[sku] = product.variants[0].id;
      await api("POST", "/stock/adjustments", {
        warehouse_id: warehouse.id,
        opening: true,
        reason: "Opening stock",
        lines: [{ variant_id: made[sku], quantity: stock, unit_cost: "60" }],
      });
    }
    for (const [name, customer_type, state_code] of [
      ["Shree Distributors", "distributor", "27"],
      ["Anand Medical", "retailer", "24"],
    ]) {
      const c = { name, customer_type, state_code, credit_limit: "50000", credit_days: 30, status: "approved" };
      made[name] = await api("POST", "/customers", {
        ...c,
        email_opt_in: false,
        sms_opt_in: false,
        whatsapp_opt_in: false,
      });
    }
  });

  await step("sign in, first sync, register the till", async () => {
    await openApp();
    await sees("Server address");
    await fill("Server address", "http://erp.example.com");
    await fill("Email", email);
    await fill("Password", password);
    await press("Sign in");
    await sees("Must use https.");
    await fill("Server address", `http://localhost:${CABLE}`);
    await fill("Password", "wrong password");
    await press("Sign in");
    await sees("The email or password is not right.");
    await fill("Password", password);
    await press("Sign in");
    await sees("Set up this till");
    await sees("Last sync");
    await fill("Name", "Front counter");
    await press("Register till");
    await sees("Till P01, Front counter");
  });

  await step("offline: a counter sale with the scanner and the keyboard, more than is in stock", async () => {
    plug(false);
    await press("Sync now");
    await sees("Offline. You can keep working");
    await click(find("field", "Scan or search"));
    for (const code of ["ASH0001", "ASH0001", "ASH0001", "TRI0001"]) await keys(code + KEY.Enter);
    await sees("Only 2 in stock");
    await sees("₹1,002.00");
    await keys(KEY.F8 + "2000");
    await sees("₹998.00");
    await shot("1-counter-offline");
    await keys(KEY.F9);
    await sees("Give change");
    await sees("only 2 in stock");
    made.bill = /Bill (P01\/\S+) for/.exec(await text())[1];
    await sees("1 waiting to send");
    await shot("2-receipt-offline");
    await keys(KEY.Enter);
    await sees("Ready for the next customer");
  });

  await step("offline: order, new customer, visit and payment at phone width", async () => {
    await size(400, 860);
    await go("/customers");
    await sees("Shree Distributors");
    await shot("3-customers-phone");
    await press("Shree Distributors");
    await press("Take order");
    await sees("Order type");
    await click(find("field", "Scan or search"));
    await keys("triph" + KEY.Enter);
    await fill("Quantity of Triphala 100 g", "10");
    await sees("₹1,050.00");
    await sees("IGST");
    await shot("4-order-phone");
    await press("Save order");
    await sees("Waiting to send");
    await go("/new/customer");
    await fill("Name", "Nilkanth Chemist");
    await fill("GSTIN", "24AAAAV0000A1ZZ");
    await press("Save customer");
    await sees("Is not a valid GSTIN.");
    await fill("GSTIN", gstin("24"));
    await press("Save customer");
    await press("Record visit");
    await fill("Purpose", "Product introduction");
    await press("Save visit");
    await sees("Product introduction");
    await go(`/new/payment?customer=${made["Shree Distributors"].id}`);
    await fill("Amount", "500.50");
    await press("Save payment");
    await sees("₹500.50");
    await sees("5 waiting to send");
  });

  await step("the page never scrolls sideways", async () => {
    for (const path of ["/sale", "/customers", "/new/order", "/new/visit", "/records", "/refused"]) {
      await go(path);
      await sleep(200);
      const wide = await js("return document.documentElement.scrollWidth - innerWidth");
      assert(wide <= 0, `${path} by ${wide}px`);
    }
  });

  await step("signing out warns about unsent records", async () => {
    await press("Asha Patel");
    await press("Sign out");
    await sees("5 records have not reached the server.");
    await shot("5-sign-out-warning-phone");
    await press("Stay signed in");
  });

  await step("restart without a connection opens the same store", async () => {
    await closeApp();
    await openApp();
    await size(1240, 820);
    await sees("Till P01, Front counter");
    await sees("5 waiting to send");
    await sees("Offline. You can keep working");
  });

  await step("nothing readable is on the disk", async () => {
    const dir = join(process.env.XDG_DATA_HOME, "app.businessos.field");
    const files = readdirSync(dir, { recursive: true }).map((f) => join(dir, f));
    const found = files.filter((f) => statSync(f).isFile() && !f.endsWith(".lock"));
    assert(found.some((f) => f.endsWith(".db")));
    for (const f of found)
      for (const secret of [email, "Shree Distributors", "refresh_token", "SQLite format"])
        assert(!readFileSync(f).includes(secret), `${f} contains "${secret}"`);
  });

  await step("back online everything arrives exactly once and the journal balances", async () => {
    plug(true);
    await press("Sync now");
    await gone("waiting to send");
    await sees("Online");
    await press("Sync now");
    await sleep(1000);
    const org = sql("SET app.auth_scope = 'on'; SELECT id FROM organizations");
    const query = (q) => sql(`SET app.org_id = '${org}'; ${q}`);
    assert.equal(query("SELECT invoice_no || ' ' || grand_total FROM invoices"), `${made.bill} 1002.00`);
    assert.equal(query("SELECT channel || ' ' || grand_total FROM sales_orders ORDER BY 1"), "mr 1050.00\npos 1002.00");
    assert.equal(query("SELECT count(*) FROM visits"), "1");
    assert.equal(query("SELECT amount FROM payments ORDER BY amount"), "500.50\n1002.00");
    assert.equal(query("SELECT count(*) FROM parties WHERE name = 'Nilkanth Chemist'"), "1");
    assert.equal(query("SELECT status || count(*) FROM sync_mutations GROUP BY status"), "applied5");
    assert.equal(query("SELECT sum(debit) - sum(credit) FROM journal_lines"), "0.00");
    const uneven = "SELECT entry_id FROM journal_lines GROUP BY entry_id HAVING sum(debit) <> sum(credit)";
    assert.equal(query(uneven), "");
  });

  await step("a refused order is explained, corrected and accepted", async () => {
    plug(false);
    await press("Sync now");
    await sees("Offline. You can keep working");
    for (const customer of ["Anand Medical", "Shree Distributors"]) {
      await go(`/new/order?customer=${made[customer].id}`);
      await sees("Order type");
      await click(find("field", "Scan or search"));
      await keys("ASH0001" + KEY.Enter);
      await sees("Credit left now");
      await press("Save order");
      await sees("Waiting to send");
      await go("/records");
    }
    const c = await api("GET", `/customers/${made["Anand Medical"].id}`);
    await api("PUT", `/customers/${c.id}`, { ...c, status: "blocked" });
    plug(true);
    await press("Sync now");
    await press("1 refused");
    await sees("Refused records");
    await sees("The office has not approved this customer, or has blocked them.");
    await shot("6-refused");
    await press("Correct and send again");
    await sees("Correct order");
    await pick("Customer", "Shree");
    await press("Send again");
    await sees("Saved on the server");
    await gone("refused");
  });

  await step("dark theme", async () => {
    await go("/sale");
    await press("Asha Patel");
    await press("Dark theme");
    await click(find("field", "Scan or search"));
    await keys("TRI0001" + KEY.Enter);
    await sees("₹105.00");
    await shot("7-counter-dark");
  });

  await step("sign out and back in", async () => {
    await press("Asha Patel");
    await press("Sign out");
    await sees("You need an internet connection to sign in again.");
    await click(js(`return document.querySelector("[role=alertdialog] button:last-child")`));
    await sees("Server address");
    await fill("Email", email);
    await fill("Password", password);
    await press("Sign in");
    await sees("Till P01, Front counter");
    await closeApp();
  });
} finally {
  if (session) await closeApp().catch(() => {});
  cable.close();
  plug(false);
  await Promise.all(children.map((c) => (c.exitCode === null ? new Promise((r) => (c.on("exit", r), c.kill())) : 0)));
  sql(`DROP DATABASE IF EXISTS ${database}`, "postgres");
}
process.exitCode = failures ? 1 : 0;
