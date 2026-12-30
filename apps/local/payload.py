"""Packs PostgreSQL and the built web app into the archive that BusinessOS.exe carries.

    python apps/local/payload.py windows payload.tar.gz [folder with vcruntime140.dll and its companions]
"""

import hashlib
import io
import os
import sys
import tarfile
import urllib.request
import zipfile
from pathlib import Path

VERSION = "16.12.0"
SHA256 = {
    "windows": "c3a003edfdc4d18059c0f6e041e6271e12ecb74cc9e01ae48f6ec2c8d586c76a",
    "linux": "74c257ff432e96f0b08015bb146fbeb9cc9a1a73b3538094d6dbc91e54c86b42",
}
MAVEN = os.environ.get("MAVEN_CENTRAL", "https://repo1.maven.org/maven2")
WEB = Path(__file__).parents[1] / "admin-web" / "dist"
RUNTIME = ["msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll"]


def wanted(name: str) -> bool:
    file = name.rsplit("/", 1)[-1]
    # Parts of the installer's graphical tools, translations and samples.
    return not (file.startswith("wx") or file == "testplug.dll" or "/locale/" in name or "/contrib/" in name)


def main() -> None:
    system, out = sys.argv[1], sys.argv[2]
    artifact = f"embedded-postgres-binaries-{system}-amd64"
    url = f"{MAVEN}/io/zonky/test/postgres/{artifact}/{VERSION}/{artifact}-{VERSION}.jar"
    with urllib.request.urlopen(url, timeout=120) as r:
        jar = r.read()
    if hashlib.sha256(jar).hexdigest() != SHA256[system]:
        sys.exit(f"{url} is not the expected file")
    with zipfile.ZipFile(io.BytesIO(jar)) as z:
        inner = z.read(next(n for n in z.namelist() if n.endswith(".txz")))
    if not (WEB / "index.html").is_file():
        sys.exit(f"build the web app first: {WEB} is missing")
    with tarfile.open(fileobj=io.BytesIO(inner)) as pg, tarfile.open(out, "w:gz", compresslevel=9) as target:
        for member in pg:
            member.name = "pgsql/" + member.name.removeprefix("./")
            if not wanted(member.name):
                continue
            target.addfile(member, pg.extractfile(member) if member.isreg() else None)
        for file in sorted(WEB.rglob("*")):
            if file.is_file() and file.suffix != ".map":
                target.add(file, "web/" + file.relative_to(WEB).as_posix())
        if len(sys.argv) > 3:
            for name in RUNTIME:
                target.add(Path(sys.argv[3]) / name, f"pgsql/bin/{name}")
    print(f"{out}: {os.path.getsize(out) / 1e6:.0f} MB")


main()
