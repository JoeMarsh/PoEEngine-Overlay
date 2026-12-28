"""Build the portable ZIP or derive the exact inventory the updater verifies."""
import argparse
import base64
import hashlib
import json
from pathlib import Path
import re
import shutil
import stat
import zipfile

ROOT = Path(__file__).resolve().parents[1]
EXE = "poe2_overlay.exe"
DOCS = ("README.md", "LICENSE", "NOTICE", "PRIVACY.md")
TARGET = "JoeMarsh/PoEEngine-Overlay/windows-x86_64/v1"


def sha256(stream):
    return hashlib.file_digest(stream, "sha256").digest()


def encode(digest):
    return base64.b64encode(digest).decode("ascii")


def validate(name):
    if name not in (EXE, *DOCS) and not name.startswith("resources/"):
        raise ValueError(f"Unexpected path {name}")
    parts = name.split("/")
    if len(parts) > 32 or len(name.encode()) > 512:
        raise ValueError("Resource path too long")
    for part in parts:
        if (not part or part.startswith(".") or part.endswith((" ", "."))
                or part.lower() == "agents.md" or part.lower().endswith((".key", ".pem", ".pfx", ".p12"))
                or re.search(r'[\\:*?"<>|~\x00-\x1f\x7f-\x9f]', part)
                or re.fullmatch(r"CON|PRN|AUX|NUL|CONIN\$|CONOUT\$|(?:COM|LPT)[0-9¹²³]",
                                part.split(".")[0].rstrip(), flags=re.I)):
            raise ValueError(f"Unsafe resource path {name}")


def package(archive, build):
    # Only use the explicitly staged runtime tree. Never crawl a sibling checkout.
    files = {name: ROOT / name for name in DOCS}
    files[EXE] = build / EXE
    resources = build / "resources"
    if resources.exists():
        for path in [resources, *resources.rglob("*")]:
            if path.is_symlink() or path.is_junction():
                raise ValueError("Linked resources are not supported")
            if path.is_file():
                name = path.relative_to(build).as_posix()
                validate(name)
                files[name] = path
    archive.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(files[EXE], archive.parent / EXE)
    with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as out:
        for name, path in sorted(files.items()):
            out.write(path, name)


def inventory(archive, version):
    size = archive.stat().st_size
    if not 0 < size <= 512 << 20:
        raise ValueError("Archive exceeds updater limits")
    files = {}
    seen = set()
    with zipfile.ZipFile(archive) as source:
        entries = source.infolist()
        if len(entries) > 20000 or sum(item.file_size for item in entries) > 1 << 30:
            raise ValueError("Expanded package exceeds updater limits")
        for item in entries:
            name = item.filename
            validate(name)
            if name.casefold() in seen or stat.S_ISLNK(item.external_attr >> 16):
                raise ValueError("Duplicate or symlink in package")
            seen.add(name.casefold())
            with source.open(item) as stream:
                files[name] = encode(sha256(stream))
    required = ("runtime/pob_worker.exe", "runtime/lua51.dll", "runtime/lua-utf8.dll",
                "runtime/z.dll", "src/HeadlessWrapper.lua", "src/compare.lua", "LICENSE.md",
                "src/TreeData/1_0/tree.lua", "revision.txt")
    if any("resources/pob/" + path not in files for path in required):
        raise ValueError("Missing PoB2 resources. Run scripts/stage_pob.py after the release build.")
    if not set((EXE, *DOCS)).issubset(files):
        raise ValueError("Incomplete package")
    with (archive.parent / EXE).open("rb") as stream:
        exe_digest = sha256(stream)
    if encode(exe_digest) != files[EXE]:
        raise ValueError("Standalone executable differs from ZIP")
    with archive.open("rb") as stream:
        digest = sha256(stream)
    return dict(target=TARGET, version=version, size=size, sha256=encode(digest), files=files)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("dist", type=Path)
    parser.add_argument("--build", type=Path, help="Build ZIP first from this release directory")
    args = parser.parse_args()
    version = json.loads((ROOT / "src-tauri/tauri.conf.json").read_text(encoding="utf-8-sig"))["version"]
    if not re.fullmatch(r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}", version):
        raise ValueError("Expected a stable version")
    archive = args.dist / f"poe2_overlay-v{version}-windows-x86_64.zip"
    if args.build:
        package(archive, args.build)
    manifest = inventory(archive, version)
    (args.dist / "inventory.json").write_text(json.dumps(manifest, separators=(",", ":")), encoding="utf-8")
    sums = "".join(f"{base64.b64decode(value).hex()}  {name}\n"
                   for name, value in [(EXE, manifest["files"][EXE]), (archive.name, manifest["sha256"])])
    (args.dist / "SHA256SUMS.txt").write_text(sums, encoding="ascii", newline="\n")


if __name__ == "__main__":
    main()
