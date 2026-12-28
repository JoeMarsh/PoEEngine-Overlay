"""Prepare private fixtures and the experimental native comparison harness."""
from pathlib import Path
import gzip
import hashlib
import subprocess
import json
import shutil
import sys

ROOT = Path(__file__).resolve().parents[1]
ENGINE = ROOT.parent / "Pathofexile2BuildEngine"
POB = ENGINE / "vendor/PathofBuilding-PoE2"
LOCAL = ROOT / ".local"
TRADE = ROOT.parent / "PoEEngine-Trade"
# Upgrade both adapters together and rerun the comparison suite before adoption.
PREVIEW = "619b4e80d4c8e90079dd3c6d21d6815f825445a8"
STAMP = LOCAL / "comparison-version.json"


def revision():
    git = ["git", "-C", str(POB)]
    current = subprocess.check_output(git + ["rev-parse", "HEAD"], text=True).strip()
    if current != PREVIEW or subprocess.run(git + ["diff", "--quiet", "HEAD", "--", "src", "runtime"]).returncode:
        raise SystemExit("Preview differs from the lab pin. Review the change before updating PREVIEW.")
    return current


def fingerprint():
    return {"preview": revision(), "tree": "1_0",
            "browserSha256": hashlib.sha256((LOCAL/"pob.gz").read_bytes()).hexdigest()}


FIXTURES = {
    "attack": "leveling_witchhunter_fragmentation_rounds_20261213_005626/lv95_fragmentation_rounds.xml",
    "spell": "top5_trained_ssf_20261213_000445/rank2_shaman_flameblast.xml",
    "minion": "top5_trained_ssf_20261213_000445/rank1_shaman_summon_spectre.xml",
}


def stage():
    LOCAL.mkdir(exist_ok=True)
    for name, file in FIXTURES.items():
        src = ENGINE / "data/output" / file
        if src.exists():
            shutil.copyfile(src, LOCAL / (name + ".xml"))
    target = LOCAL / "headless"
    for folder in ["runtime/lua", "src"]:
        for path in (POB / folder).rglob("*.lua"):
            rel = path.relative_to(POB / folder)
            if rel.parts[0] in ("build", "Export", "Assets") or "cache" in rel.parts:
                continue
            if rel.parts[0] == "TreeData" and len(rel.parts)>2 and rel.parts[1] != "1_0":
                continue
            out = target / folder / rel
            out.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, out)
    for dll in ("lua51", "lua-utf8", "zlib1", "z", "msvcr100", "vcruntime140", "msvcp140"):
        shutil.copy(POB / "runtime" / (dll + ".dll"), target / "runtime")
    shutil.copyfile(POB / "LICENSE.md", target / "LICENSE.md")


def bundle():
    sys.path.insert(0, str(ENGINE / "src"))
    from poe2_engine.wasm_packager import _collect_pob2_headless_files
    files = _collect_pob2_headless_files(POB, "1_0")
    files.pop("engine_bridge.lua", None)
    files = {k: v for k, v in files.items() if k.endswith(".lua") and "/cache/" not in k}
    (LOCAL / "pob.gz").write_bytes(gzip.compress(json.dumps(files, ensure_ascii=False).encode(), 5, mtime=0))


def browser(native):
    dest = TRADE / ("dist/pob-native" if native else "dist/pob-lab")
    shutil.copytree(TRADE / "extension", dest, dirs_exist_ok=True)
    lab = dest / "lab"
    lab.mkdir(exist_ok=True)
    shutil.copy(STAMP, lab)
    for path in (TRADE / "lab").glob("*.js"):
        if not native or path.name in ("controller.js", "rows.js"):
            shutil.copy(path, lab)
    if native:
        (lab / "rows.js").open("a").write('\nglobalThis.pobNative = true;\n')
    else:
        shutil.copy(ROOT / "lab/compare.lua", lab)
        for file in ("dist/index.js", "dist/glue.wasm", "LICENSE"):
            shutil.copy(LOCAL / "node_modules/wasmoon" / file, lab)
        shutil.copy(POB / "LICENSE.md", lab)
        shutil.copy(LOCAL / "pob.gz", lab)
        (lab / "offscreen.html").write_text('<!doctype html><script src="pool.js"></script>')
    manifest = json.loads((dest / "manifest.json").read_text())
    if not native:
        manifest["host_permissions"].append("http://127.0.0.1/*")
        popup = dest / "src/popup.html"
        popup.write_text(popup.read_text(encoding="utf-8").replace("</body>", '<script src="../lab/connect.js"></script></body>'), encoding="utf-8")
    manifest["permissions"].append("nativeMessaging" if native else "offscreen")
    manifest["content_scripts"][1]["js"].insert(0, "lab/rows.js")
    (dest / "manifest.json").write_text(json.dumps(manifest, indent=2))
    (dest / "src/background.js").open("a").write('\nimport "../lab/controller.js";\n')


if __name__ == "__main__":
    revision()
    if "--browser" in sys.argv:
        stage()
        bundle()
        STAMP.write_text(json.dumps(fingerprint(),indent=2))
    elif "--refresh" not in sys.argv:
        stage()
        if not (LOCAL/"pob.gz").exists():
            raise SystemExit("Native staged. Use --browser to prepare the extension too.")
    if not STAMP.exists() or json.loads(STAMP.read_text()) != fingerprint():
        raise SystemExit("Run prepare.py --browser to stage the same revision in both apps.")
    browser(True)
