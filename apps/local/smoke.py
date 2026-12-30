"""Uses the finished program like its owner would: python apps/local/smoke.py <BusinessOS.exe>"""

import atexit
import json
import os
import signal
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
import uuid
from pathlib import Path

EXE = str(Path(sys.argv[1]).resolve())
WINDOWS = os.name == "nt"
# The second argument is a folder name, such as the user name of a customer.
home = Path(tempfile.mkdtemp(prefix="Business OS ")) / (sys.argv[2] if len(sys.argv) > 2 else "data folder")
env = {**os.environ, "BUSINESSOS_HOME": str(home), "BUSINESSOS_NO_BROWSER": "1"}
LOGIN = {"email": "owner@example.test", "password": "correct horse battery"}
url = token = ""


def call(method: str, path: str, body: object = None, host: str | None = None) -> tuple[int, str]:
    headers = {"content-type": "application/json", "idempotency-key": str(uuid.uuid4())}
    if token:
        headers["authorization"] = f"Bearer {token}"
    if host:
        headers["host"] = host
    data = None if body is None else json.dumps(body).encode()
    try:
        with urllib.request.urlopen(urllib.request.Request(url + path, data, headers, method=method), timeout=30) as r:
            return r.status, r.read().decode()
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode()


def api(method: str, path: str, body: object = None) -> dict:
    status, text = call(method, "/api/v1" + path, body)
    assert status < 300, f"{method} {path}: {status} {text}"
    return json.loads(text) if text else {}


def start() -> subprocess.Popen:
    global url
    began = time.time()
    (home / "address.txt").unlink(missing_ok=True)  # a killed program leaves it behind
    flags = subprocess.CREATE_NEW_PROCESS_GROUP if WINDOWS else 0
    p = subprocess.Popen([EXE], env=env, stdin=subprocess.DEVNULL, creationflags=flags)
    atexit.register(p.kill)
    address = home / "address.txt"
    while not address.exists() or not address.read_text():
        assert p.poll() is None, "it stopped"
        assert time.time() - began < 240, "it does not start"
        time.sleep(0.2)
    url = address.read_text()
    assert call("GET", "/health")[0] == 204
    print(f"ok    started in {time.time() - began:.1f} s at {url}", flush=True)
    return p


def stop(p: subprocess.Popen) -> None:
    began = time.time()
    p.send_signal(signal.CTRL_BREAK_EVENT if WINDOWS else signal.SIGTERM)
    assert p.wait(60) == 0
    # Windows allows a closing window five seconds.
    assert time.time() - began < 5, f"stopping took {time.time() - began:.1f} s"


def run(*args: str) -> subprocess.CompletedProcess:
    return subprocess.run([EXE, *args], env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=120)


def sign_in() -> None:
    global token
    token = ""
    token = api("POST", "/auth/login", LOGIN)["access_token"]


def bills() -> int:
    return len(api("GET", "/invoices")["items"])


def sell() -> None:
    sale = {"id": str(uuid.uuid4()), "customer_id": None, "warehouse_id": warehouse, "offline": None,
            "items": [{"variant_id": variant, "quantity": "1", "unit_price": None, "price_includes_tax": None,
                       "discount_percent": "0", "gst_rate": None}],
            "tenders": [{"method": "cash", "amount": "299.00", "reference": None}]}
    api("POST", "/pos/sales", sale)


p = start()
status, page = call("GET", "/register")
assert status == 200 and "<html" in page
assert call("GET", "/api/v1/nothing")[0] == 404
assert call("GET", "/api/marketing/v1/campaigns")[0] == 404
assert call("GET", "/health", host="evil.example")[0] == 421
token = api("POST", "/auth/register", {**LOGIN, "organization_name": "Test Ayurveda", "state_code": "24", "gstin": None,
                                       "full_name": "Owner"})["access_token"]
product = api("POST", "/products", {
    "category_id": None, "name": "अश्वगंधा Ashwagandha", "brand": None, "description": None, "hsn_code": "30049011",
    "gst_rate": "5", "unit": "pcs", "track_batches": False, "is_active": True, "version": None,
    "variants": [{"id": None, "sku": "ASH", "barcode": "ASH0001", "name": "", "mrp": "320", "sale_price": "299",
                  "sale_price_includes_tax": True, "purchase_price": "110", "reorder_level": "0", "is_active": True}]})
variant = product["variants"][0]["id"]
found = api("GET", "/warehouses")
warehouse = (found["items"] if isinstance(found, dict) else found)[0]["id"]
api("POST", "/stock/adjustments", {"warehouse_id": warehouse, "reason": "Opening stock", "opening": True, "lines": [
    {"variant_id": variant, "batch": None, "quantity": "20", "unit_cost": "110"}]})
sell()
assert bills() == 1
bill = api("GET", "/invoices/" + api("GET", "/invoices")["items"][0]["id"])
assert api("GET", "/products/" + product["id"])["variants"][0]["sku"] == "ASH"
returned = {"reason": "Damaged", "items": [{"invoice_item_id": bill["items"][0]["id"], "quantity": "1", "restock": True}]}
api("POST", f"/invoices/{bill['id']}/returns", returned)
print("ok    a business, a product, stock, a bill and a return")

again = run()
assert again.returncode == 0 and url in again.stdout, again
assert run("backup").returncode != 0
print("ok    a second start finds the first; no backup while running")
stop(p)

p = start()
sign_in()
assert bills() == 1
status, text = call("POST", "/api/v1/auth/register", {**LOGIN, "email": "x@example.test", "organization_name": "X",
                                                      "state_code": "24", "gstin": None, "full_name": "X"})
assert status == 403, text
print("ok    the data is still there, and nobody else can register")

sell()
p.kill()
p.wait()
p = start()
sign_in()
assert bills() == 2
print("ok    nothing is lost when the program is killed")
stop(p)

made = run("backup")
assert made.returncode == 0, made
backup = max((home / "backups").glob("*.tar.gz"))
p = start()
sign_in()
sell()
assert bills() == 3
stop(p)
restored = run("restore", str(backup))
assert restored.returncode == 0, restored
p = start()
sign_in()
assert bills() == 2
stop(p)
assert run("restore", EXE).returncode != 0
print(f"ok    backup ({backup.stat().st_size / 1e6:.0f} MB) and restore")
print("passed")
