"""Stage the pinned, tracked headless subset beside the Windows candidate."""
import argparse
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
PIN = "619b4e80d4c8e90079dd3c6d21d6815f825445a8"
FILES = {"runtime/lua51.dll","runtime/lua-utf8.dll","runtime/z.dll","runtime/vcruntime140.dll","LICENSE.md"}


def selected(name):
    if name in FILES:
        return True
    if not name.endswith(".lua") or not name.startswith(("src/", "runtime/lua/")):
        return False
    parts = Path(name).parts
    if parts[1].lower() in {"assets","test","export","build","fonts"} or "cache" in parts:
        return False
    return parts[1] != "TreeData" or len(parts) == 3 or parts[2] == "1_0"


def stage(pob, build):
    def git(*args):
        return subprocess.check_output(["git","-C",pob,*args]).decode().strip()
    if git("rev-parse","HEAD") != PIN or git("diff","--name-only","HEAD","--","src","runtime","LICENSE.md"):
        raise ValueError("Check out the reviewed clean Preview revision " + PIN)
    if PIN not in (ROOT / "src-tauri/src/trade_sync.rs").read_text(encoding="utf-8"):
        raise ValueError("Update the paired Trade comparison revision")
    names = {p for p in git("ls-files","-z").split("\0") if selected(p)}
    if not FILES <= names or "src/HeadlessWrapper.lua" not in names:
        raise ValueError("Incomplete Preview checkout")
    target = build/"resources/pob"
    target.parent.mkdir(exist_ok=True, parents=True)
    if target.is_symlink() or target.is_junction() or target.parent.is_symlink() or target.parent.is_junction():
        raise ValueError("Unexpected resource link")
    with tempfile.TemporaryDirectory(dir=target.parent) as tmp:
        stage = Path(tmp)/"pob"
        for name in sorted(names):
            output = stage/name
            output.parent.mkdir(exist_ok=True,parents=True)
            shutil.copyfile(pob/name,output)
        shutil.copyfile(ROOT/"lab/compare.lua",stage/"src/compare.lua")
        shutil.copyfile(build/"pob_worker.exe",stage/"runtime/pob_worker.exe")
        (stage/"revision.txt").write_text(PIN,encoding="ascii")
        if target.exists():
            if not (target/"revision.txt").is_file():
                raise ValueError("Refusing to overwrite an unmanaged folder")
            target.rename(Path(tmp)/"old")
        stage.rename(target)
    print("Staged",len(names),"Preview files plus the Windows worker, bridge and revision.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--pob", type=Path, default=ROOT.parent/"Pathofexile2BuildEngine/vendor/PathOfBuilding-PoE2")
    parser.add_argument("--build", type=Path, default=ROOT/"src-tauri/target/release")
    args = parser.parse_args()
    stage(args.pob,args.build)
