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
const run = (command, args, env = {}, errors = "inherit") => {
  const child = spawn(command, args, { env: { ...process.env, ...env }, stdio: ["ignore", "ignore", errors] });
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
  const res = await fetch(`http://127.0.0.1:${DRIVER}${path}`, {
    method,
    body: body && JSON.stringify(body),
    signal: AbortSignal.timeout(30_000),
  });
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
  button: `const seen = e => e.checkVisibility() && !e.disabled;
    return [...document.querySelectorAll("button,a,[role=menuitem]")].filter(seen).findLast(b =>
      (b.getAttribute("aria-label") ?? b.textContent).trim() === arguments[0])`,
};
const find = (how, name) => until(`${how} "${name}"`, () => js(FIND[how], name));
async function click(found) {
  const e = await found;
  // The driver itself only scrolls until the element is behind the bottom bar.
  await js("arguments[0].scrollIntoView({ block: 'center' })", e);
  // A message may cover it for a moment.
  await until("click", async () => (await inWindow("POST", `/element/${e[ELEMENT]}/click`, {})) === null, 5000);
}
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
const text = () => js("return document.body.innerText");
const sees = (what) => until(`text "${what}"`, async () => (await text()).includes(what));
const gone = (what) => until(`no text "${what}"`, async () => !(await text()).includes(what));
const go = (hash) => js("location.hash = arguments[0]", hash);
const size = (width, height) => inWindow("POST", "/window/rect", { width, height, x: 0, y: 0 });
async function shot(name) {
  if (!shots) return;
  await sleep(1000);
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
  let server = run(join(target, "businessos-server"), ["serve"], env);
  cable.listen(CABLE, "127.0.0.1");
  // What tauri-driver would set. The desktop services the bus starts complain a lot; none of them is needed.
  const automation = { TAURI_AUTOMATION: "true", TAURI_WEBVIEW_AUTOMATION: "true" };
  run("WebKitWebDriver", [`--port=${DRIVER}`], automation, process.env.SMOKE_VERBOSE ? "inherit" : "ignore");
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

  // The change feed holds changes back while any older transaction in the PostgreSQL cluster is still running.
  const seeded = sql("SELECT pg_current_xact_id()");
  const released = `SELECT pg_snapshot_xmin(pg_current_snapshot()) > '${seeded}'::xid8`;
  await until("change feed", () => sql(released) === "t", 60_000);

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
      for (const secret of [
        email,
        "Shree Distributors",
        "refresh_token",
        ...(f.endsWith(".db") ? ["SQLite format"] : []),
      ])
        assert(!readFileSync(f).includes(secret), `${f} contains "${secret}"`);
  });

  await step("back online everything arrives exactly once and the journal balances", async () => {
    plug(true);
    await press("Sync now");
    await gone("waiting to send");
    await sees("Online");
    await press("Sync now");
    await sleep(1000);
    const org = (made.org = sql("SET app.auth_scope = 'on'; SELECT id FROM organizations"));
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
    await go(`/new/order?customer=${made["Anand Medical"].id}`);
    await sees("Order type");
    await click(find("field", "Scan or search"));
    for (const code of ["ASH0001", "TRI0001"]) await keys(code + KEY.Enter);
    await sees("₹404.00");
    await press("Save order");
    await press("Record a visit for it");
    await fill("Purpose", "Order");
    await press("Save visit");
    await sees("2 waiting to send");
    const { items } = await api("GET", "/products?q=Ashwagandha");
    const product = await api("GET", `/products/${items[0].id}`);
    await api("PUT", `/products/${product.id}`, { ...product, is_active: false });
    plug(true);
    await press("Sync now");
    await press("2 refused");
    await sees("Ashwagandha 60 capsules is not active.");
    await sees("These wait for it:");
    await shot("6-refused");
    await click(js(`return document.querySelector("a[href$='/edit']")`));
    await sees("Correct order");
    await press("Remove Ashwagandha 60 capsules");
    await sees("₹105.00");
    await press("Send again");
    await sees("Saved on the server");
    await press("1 refused");
    await press("Send again unchanged");
    await sees("Nothing was refused");
    await gone("waiting to send");
    const visit = "SELECT o.grand_total FROM visits v JOIN sales_orders o ON o.id = v.order_id";
    assert.equal(sql(`SET app.org_id = '${made.org}'; ${visit}`), "105.00");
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

  await step("a split payment with the rest on credit", async () => {
    await click(find("field", "Customer"));
    await until("search", () => js("return document.activeElement.placeholder === 'Name, code or phone'"));
    await keys("anand");
    await until("one match", () => js("return document.querySelectorAll('[role=option]').length === 1"));
    await keys(KEY.Enter);
    await sees("Anand Medical");
    await fill("Cash amount", "50");
    await press("Split payment");
    await fill("UPI amount", "30");
    await press("Complete, ₹25.00 on credit");
    await sees("₹25.00 is on Anand Medical's account.");
    await sees("No change to give");
    await gone("waiting to send");
    const paid = "SELECT sum(amount) FROM payments WHERE party_id";
    assert.equal(sql(`SET app.org_id = '${made.org}'; ${paid} = '${made["Anand Medical"].id}'`), "80.00");
  });

  await step("an ended session: work goes on, and signing in again sends it", async () => {
    // With another signing secret no access token is valid any more.
    server.kill();
    sql("SET app.auth_scope = 'on'; UPDATE refresh_tokens SET revoked_at = now()");
    server = run(join(target, "businessos-server"), ["serve"], { ...env, JWT_SECRET: env.JWT_SECRET.toUpperCase() });
    token = (await until("server", () => api("POST", "/auth/login", { email, password }))).access_token;
    await go(`/new/payment?customer=${made["Anand Medical"].id}`);
    await fill("Amount", "25");
    await press("Save payment");
    await sees("Your session has ended. You can keep working");
    await sees("1 waiting to send");
    await press("Sign in again");
    await fill(`Password of ${email}`, password);
    await press("Sign in");
    await gone("waiting to send");
    await sees("Online");
  });

  await step("a refused record can be discarded with a reason", async () => {
    plug(false);
    await press("Sync now");
    await sees("Offline. You can keep working");
    await go(`/new/order?customer=${made["Anand Medical"].id}`);
    await sees("Order type");
    await click(find("field", "Scan or search"));
    await keys("TRI0001" + KEY.Enter);
    await sees("₹105.00");
    await press("Save order");
    await sees("Waiting to send");
    const { items } = await api("GET", "/products?q=Triphala");
    const product = await api("GET", `/products/${items[0].id}`);
    await api("PUT", `/products/${product.id}`, { ...product, is_active: false });
    plug(true);
    await press("Sync now");
    await press("1 refused");
    await press("Discard");
    await fill("Reason", "Not sold any more");
    await press("Discard");
    await sees("Nothing was refused");
  });

  // Saved through the app's own command, because the forms always use today.
  const lateReceipt = (days) =>
    inWindow("POST", "/execute/async", {
      script: `window.__TAURI_INTERNALS__.invoke("save_record", { draft: arguments[0] }).then(...Array(2).fill(arguments[1]))`,
      args: [
        {
          kind: "payment.create",
          payload: {
            id: crypto.randomUUID(),
            direction: "in",
            party_id: made["Anand Medical"].id,
            method: "cash",
            amount: "7",
            paid_at: new Date(Date.now() - days * 86_400_000).toISOString(),
          },
        },
      ],
    });
  await step("a receipt dated in a closed period is explained and corrected", async () => {
    const yesterday = new Date(Date.now() - 86_400_000).toISOString().slice(0, 10);
    await api("PUT", "/accounting/closed-period", { closed_until: yesterday });
    await lateReceipt(3);
    await press("1 refused");
    await sees("The office has closed the books for the date of this record.");
    await shot("8-closed-period");
    await press("Correct and send again");
    const received = await find("field", "Received");
    await js(
      `const [e, now] = arguments;
       Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(e, now);
       e.dispatchEvent(new Event("input", { bubbles: true }))`,
      received,
      new Date().toLocaleString("sv-SE", { timeZone: "Asia/Kolkata" }).slice(0, 16).replace(" ", "T"),
    );
    await press("Send again");
    await sees("Saved on the server");
    await gone("refused");
  });

  await step("a field representative gets only the field screens", async () => {
    const role = (await api("GET", "/roles")).find(
      (r) => r.permissions.includes("visits.create") && !r.permissions.includes("*"),
    );
    made.rep = { email: "ravi@example.test", full_name: "Ravi Shah", password, role_id: role.id };
    Object.assign(made.rep, await api("POST", "/users", { ...made.rep, phone: null, territory_id: null }));
    await press("Asha Patel");
    await press("Sign out");
    await sees("You need an internet connection to sign in again.");
    await press("Sign out");
    await sees("Server address");
    await fill("Email", made.rep.email);
    await fill("Password", password);
    await press("Sign in");
    await press("Customers");
    await sees("Ravi Shah");
    await sees("Anand Medical");
    await gone("Counter");
    await go("/sale");
    await sees("This page is not available for your role");
    await go("/records");
    await sees("Nothing here");
  });

  await step("a receipt older than 31 days is explained", async () => {
    await api("PUT", "/accounting/closed-period", { closed_until: null });
    await lateReceipt(40);
    await press("1 refused");
    await sees("This record reached the server too late for your role.");
  });

  await step("a new role brings its screens and records without looking like an error", async () => {
    const role = (await api("GET", "/roles")).find((r) => r.permissions.includes("*"));
    await api("PUT", `/users/${made.rep.id}`, { ...made.rep, password: null, role_id: role.id, is_active: true });
    await js(`window.seen = new Set();
      new MutationObserver(() => seen.add(document.querySelector("[aria-label=Sync] [role=status]")?.textContent))
        .observe(document.body, { subtree: true, childList: true, characterData: true })`);
    // What the end of the 15 minutes of an access token does: the app renews its session and gets the new profile.
    server.kill();
    server = run(join(target, "businessos-server"), ["serve"], env);
    await until("server", () => fetch(`http://127.0.0.1:${SERVER}/`));
    await press("Sync now");
    await until("new role", async () => {
      return js("return [...document.querySelectorAll('nav a')].some(a => a.textContent === 'Counter')");
    });
    await sees("Online");
    console.log("      sync bar:", await js("return [...seen].filter(Boolean).join(' > ')"));
    assert(!(await js("return seen.has('Sync does not work')")));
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
