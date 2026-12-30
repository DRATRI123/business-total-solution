"""Independent review of the finished program: tries to lose data and to reach it from a web page.

    python3 apps/local/recheck.py target/debug/BusinessOS      (Linux, not as root; see README.md)

Every check states the correct behaviour. It goes on after a failure and prints a summary.
"""

import atexit
import http.client
import json
import os
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import traceback
from pathlib import Path

EXE = str(Path(sys.argv[1]).resolve())
ONLY = sys.argv[2:]
LOGIN = {"email": "owner@example.test", "password": "correct horse battery"}
REGISTER = {**LOGIN, "organization_name": "Shop", "state_code": "24", "gstin": None, "full_name": "Owner"}
root = Path(tempfile.mkdtemp(prefix="recheck "))
running: list[subprocess.Popen] = []


def clean() -> None:
    for p in running:
        if p.poll() is None:
            p.terminate()
            try:
                p.wait(20)
            except subprocess.TimeoutExpired:
                p.kill()
    for pid in root.glob("*/data*/pg/postmaster.pid"):  # servers left by killed programs
        number = int(pid.read_text().split()[0])
        command = Path(f"/proc/{number}/cmdline")
        if command.exists() and str(root).encode() in command.read_bytes():
            os.kill(number, signal.SIGINT)
    time.sleep(1)
    shutil.rmtree(root, ignore_errors=True)


atexit.register(clean)


class Program:
    def __init__(self, name: str) -> None:
        self.home = root / name
        self.env = {**os.environ, "BUSINESSOS_HOME": str(self.home), "BUSINESSOS_NO_BROWSER": "1"}
        self.port = 0
        self.token = ""

    def spawn(self) -> subprocess.Popen:
        p = subprocess.Popen([EXE], env=self.env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                             stderr=subprocess.STDOUT, text=True, start_new_session=True)
        running.append(p)
        return p

    def start(self) -> subprocess.Popen:
        (self.home / "address.txt").unlink(missing_ok=True)
        p = self.spawn()
        self.wait(p)
        return p

    def wait(self, p: subprocess.Popen) -> None:
        for _ in range(900):
            if p.poll() is not None:
                raise AssertionError(f"it stopped: {p.stdout.read()}")
            a = self.home / "address.txt"
            if a.exists() and a.read_text():
                self.port = int(a.read_text().rsplit(":", 1)[1])
                return
            time.sleep(0.1)
        raise AssertionError("it does not start")

    def run(self, *args: str) -> tuple[int, str]:
        r = subprocess.run([EXE, *args], env=self.env, stdin=subprocess.DEVNULL, capture_output=True, text=True,
                           timeout=120)
        return r.returncode, r.stdout + r.stderr

    def send(self, method: str, path: str, body: object = None, **headers: str) -> tuple[int, dict, str]:
        c = http.client.HTTPConnection("127.0.0.1", self.port, timeout=30)
        h = {"content-type": "application/json", **{k.replace("_", "-"): v for k, v in headers.items()}}
        if self.token and "authorization" not in h:
            h["authorization"] = f"Bearer {self.token}"
        c.request(method, path, body if isinstance(body, str) or body is None else json.dumps(body), h)
        r = c.getresponse()
        return r.status, {k.lower(): v for k, v in r.getheaders()}, r.read().decode()

    def register(self) -> None:
        self.token = ""
        status, _, text = self.send("POST", "/api/v1/auth/register", REGISTER)
        assert status == 201, text
        self.token = json.loads(text)["access_token"]

    def sign_in(self) -> int:
        self.token = ""
        status, _, text = self.send("POST", "/api/v1/auth/login", LOGIN)
        if status == 200:
            self.token = json.loads(text)["access_token"]
        return status


def stop(p: subprocess.Popen, seconds: float = 5) -> float:
    began = time.time()
    p.terminate()
    assert p.wait(60) == 0, p.stdout.read()
    took = time.time() - began
    assert took < seconds, f"stopping took {took:.1f} s"
    return took


def ready(name: str) -> Program:
    """A stopped program that holds one business."""
    s = Program(name)
    p = s.start()
    s.register()
    stop(p)
    return s


def killed_at_every_moment_of_the_first_start() -> None:
    s = Program("first")
    for wait in [0.05, 0.3, 0.6, 1, 1.5, 2, 2.5, 3, 3.5, 4, 5, 6]:
        p = s.spawn()
        time.sleep(wait)
        p.kill()
        p.wait()
    p = s.start()
    s.register()
    stop(p)
    p = s.start()
    assert s.sign_in() == 200
    stop(p)


def two_starts_at_once() -> None:
    s = Program("twice")
    ps = [s.spawn() for _ in range(6)]
    time.sleep(1)
    for _ in range(600):
        if sum(p.poll() is None for p in ps) == 1:
            break
        time.sleep(0.1)
    alive = [p for p in ps if p.poll() is None]
    assert len(alive) == 1, [p.poll() for p in ps]
    s.wait(alive[0])
    s.register()
    stop(alive[0])


def restore_cut_short() -> None:
    """The state after a power cut between the two renames of `restore`."""
    s = ready("cut")
    data = s.home / "data"
    (s.home / "restoring").mkdir()
    shutil.copytree(data, s.home / "restoring/data")
    data.rename(s.home / "data-before-20260101-000000")
    try:
        p = s.start()
    except AssertionError:
        return  # refusing to start with an explanation is right as well
    status = s.sign_in()
    signup = s.send("GET", "/")[0]
    stop(p)
    assert status == 200, f"started with an EMPTY database (login {status}, page {signup}); both copies ignored"


def kill_and_backup() -> None:
    """A copy of a crashed database holds everything that was confirmed."""
    s = Program("crash")
    p = s.start()
    s.register()
    p.kill()
    p.wait()
    code, text = s.run("backup")
    assert code == 0, text
    file = max((s.home / "backups").glob("*.tar.gz"))
    shutil.rmtree(s.home / "data")
    code, text = s.run("restore", str(file))
    assert code == 0, text
    p = s.start()
    assert s.sign_in() == 200
    stop(p)


def backup_before_there_is_a_database() -> None:
    s = Program("nothing")
    (s.home / "data").mkdir(parents=True)
    code, text = s.run("backup")
    assert code != 0, f"reported success: {text.strip()}"


def private_files() -> None:
    s = ready("private")
    assert s.run("backup")[0] == 0
    for file in [*(s.home / "backups").glob("*.tar.gz"), s.home / "data"]:
        mode = file.stat().st_mode & 0o777
        assert mode & 0o077 == 0, f"{file.name} holds the passwords and all data and has mode {mode:o}"


def incomplete_programs_are_repaired() -> None:
    """Upgrading removes the old version's folder; cut short, that leaves half a folder for the old program."""
    s = ready("half")
    app = next(s.home.glob("app-*"))
    shutil.rmtree(app / "pgsql/bin")
    p = s.start()
    assert s.sign_in() == 200
    stop(p)


def web_pages_cannot_reach_it() -> None:
    s = Program("page")
    p = s.start()
    evil = "https://evil.example"
    for host in ["evil.example", f"evil.example:{s.port}", "127.0.0.1.evil.example", f"localhost.evil.example:{s.port}",
                 "[::1]", "", "evil@127.0.0.1", "0.0.0.0", "127.1"]:
        for path in ["/health", "/", "/api/v1/auth/me", "/api/marketing/x"]:
            assert s.send("GET", path, host=host)[0] == 421, (host, path)
    # What a page may send without asking first: no JSON. And asking first must be refused.
    for kind in ["text/plain", "application/x-www-form-urlencoded", "multipart/form-data; boundary=x", ""]:
        for path in ["register", "login", "refresh", "logout"]:
            body = REGISTER if path == "register" else {}
            status, headers, _ = s.send("POST", f"/api/v1/auth/{path}", body, content_type=kind, origin=evil)
            assert 400 <= status < 500, (kind, path, status)
            assert "access-control-allow-origin" not in headers
    for origin in [evil, "null", "http://localhost:3000", "http://127.0.0.1:3000"]:
        _, headers, _ = s.send("OPTIONS", "/api/v1/auth/register", origin=origin,
                               access_control_request_method="POST", access_control_request_headers="content-type")
        assert "access-control-allow-origin" not in headers, (origin, headers)
    s.register()
    status, headers, _ = s.send("POST", "/api/v1/auth/login", LOGIN)
    cookie = headers["set-cookie"]
    assert "HttpOnly" in cookie and "SameSite=Strict" in cookie, cookie
    status, headers, _ = s.send("GET", "/register")
    assert "frame-ancestors 'none'" in headers["content-security-policy"]
    # Outside the web folder.
    for path in ["/../data/secrets.json", "/%2e%2e/%2e%2e/data/secrets.json", "/..%2f..%2fdata/secrets.json",
                 "/..%5c..%5cdata/secrets.json", "//etc/passwd", "/%2fetc/passwd"]:
        _, _, text = s.send("GET", path)
        assert "jwt_secret" not in text and "root:" not in text, path
    stop(p)


def sign_up_closes_after_the_first_business() -> None:
    s = Program("second")
    p = s.start()
    s.register()
    status, _, text = s.send("POST", "/api/v1/auth/register", {**REGISTER, "email": "other@example.test"})
    stop(p)
    assert status == 403, f"a second business could register in the same run: {status}"


def only_this_computer() -> None:
    s = Program("network")
    p = s.start()
    pid = int((s.home / "data/pg/postmaster.pid").read_text().split()[0])
    database = int((s.home / "data/pg/postmaster.pid").read_text().splitlines()[3])
    own = [i[4][0] for i in socket.getaddrinfo(socket.gethostname(), None, socket.AF_INET)]
    own = [a for a in own if not a.startswith("127.")]
    for address in own:
        for port in [s.port, database]:
            with socket.socket() as c:
                c.settimeout(2)
                assert c.connect_ex((address, port)) != 0, f"{address}:{port} answers"
    log = (s.home / "logs/database.log").read_text()
    commands = Path(f"/proc/{pid}/cmdline").read_text() + Path(f"/proc/{p.pid}/cmdline").read_text()
    for secret in json.loads((s.home / "data/secrets.json").read_text()).values():
        assert secret not in log and secret not in commands
    stop(p)
    assert not re.search("[0-9a-f]{64}", p.stdout.read())
    print(f"      (tried from {own or 'no other address'})")


def stopping_under_load() -> None:
    s = Program("load")
    p = s.start()
    s.register()
    done = threading.Event()

    def work(n: int) -> None:
        k = 0
        while not done.is_set():
            k += 1
            body = {"code": f"C{n}-{k}", "name": "x" * 150, "customer_type": "retailer", "state_code": "24",
                    "credit_days": 0, "status": "approved", "email_opt_in": False, "sms_opt_in": False,
                    "whatsapp_opt_in": False}
            try:
                if s.send("POST", "/api/v1/customers", body)[0] == 201:
                    made.append(k)
            except (OSError, http.client.HTTPException):
                return

    made: list[int] = []
    threads = [threading.Thread(target=work, args=(n,)) for n in range(8)]
    for t in threads:
        t.start()
    # A browser tab that holds its connection.
    idle = socket.create_connection(("127.0.0.1", s.port))
    idle.sendall(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n")
    time.sleep(8)
    try:
        took = stop(p)
    finally:
        done.set()
        for t in threads:
            t.join()
    p = s.start()
    assert s.sign_in() == 200
    total = json.loads(s.send("GET", "/api/v1/customers?limit=1")[2])["total"]
    stop(p)
    assert total >= len(made), f"{len(made)} confirmed, {total} kept"
    print(f"      (stopped in {took:.1f} s, {len(made)} customers confirmed, {total} kept)")


def a_process_id_used_again() -> None:
    """After a power cut the old process id may belong to an innocent program."""
    s = Program("pid")
    p = s.start()
    s.register()
    pidfile = s.home / "data/pg/postmaster.pid"
    postmaster = int(pidfile.read_text().split()[0])
    lines = pidfile.read_text().splitlines()
    p.kill()
    p.wait()
    os.kill(postmaster, signal.SIGINT)
    for _ in range(100):
        if not pidfile.exists():
            break
        time.sleep(0.1)
    other = subprocess.Popen(["sleep", "300"], start_new_session=True)
    running.append(other)
    pidfile.write_text("\n".join([str(other.pid), *lines[1:]]) + "\n")
    try:
        p = s.start()
        stop(p)
    except AssertionError:
        pass  # refusing to start is safe
    finally:
        assert other.poll() is None, "it ended somebody else's program"


CHECKS = [killed_at_every_moment_of_the_first_start, two_starts_at_once, restore_cut_short, kill_and_backup,
          backup_before_there_is_a_database, private_files, incomplete_programs_are_repaired, web_pages_cannot_reach_it,
          sign_up_closes_after_the_first_business, only_this_computer, stopping_under_load, a_process_id_used_again]
failed = 0
for check in CHECKS:
    if ONLY and check.__name__ not in ONLY:
        continue
    try:
        check()
        print(f"ok      {check.__name__}", flush=True)
    except Exception as e:  # noqa: BLE001
        failed += 1
        last = traceback.extract_tb(e.__traceback__)[-1].lineno
        print(f"FAILED  {check.__name__}: {type(e).__name__} {str(e)[:400]} (line {last})", flush=True)
print(f"{failed} failed")
sys.exit(failed > 0)
