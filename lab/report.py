"""Summarize local distributions. Reject missing rows, stale values and cross-backend differences."""
from collections import Counter
import json
from pathlib import Path
from bench import LOCAL, summary, Host


def read(name):
    return json.loads((LOCAL/(name+".json")).read_text())


def size(folder):
    return round(sum(p.stat().st_size for p in folder.rglob("*") if p.is_file()) / 2**20, 2)


def describe(label, data):
    print(label, *summary(data))


def trade(mode):
    data = read(mode)
    rows = data["runs"]
    assert len(rows) == 10 and all(len(r["seen"]) == len(r["rust"]) == 50 for r in rows)
    print(mode, "import", data["importMs"], "cold", rows[0]["visible"][0], rows[0]["frame"])
    for i, label in enumerate(["rust 50", "rust 50 incl. IPC", "simulation"]):
        describe(label, [r[i] for r in data["rust"][1:]])
    warm = rows[1:-1]
    describe("visible", [r["visible"][0] for r in warm])
    describe("all 50", [r["frame"] for r in warm])
    describe("all 50 estimates in DOM", [max(r["rust"].values()) for r in warm])
    describe("rings visible", [r["visible"][0] for r in data["rings"]])
    describe("rings 50", [r["frame"] for r in data["rings"]])
    print("cached", rows[-1]["visible"][0], rows[-1]["frame"])
    if mode == "wasm":
        print("peak linear memory MiB by lane", [round(max(x["r"]["heapBytes"] for x in data["log"] if x["r"]["lane"]==i)/2**20) for i in sorted({x["r"]["lane"] for x in data["log"]})])
    results = Counter()
    for entry in data["log"]:
        if entry.get("item"):
            out = entry["r"]
            assert out["changes"]
            results[json.dumps([entry["item"],out["base"],out["changes"]],sort_keys=True)] += 1
    assert sum(results.values()) == (607 if mode == "shared" else 621)
    return results


if __name__ == "__main__":
    print("Milliseconds, median / nearest-rank p95 / max")
    for name, run in read("reference").items():
        print(name, "cold", round(run["cold"]), "reload", round(run["reload"]),
              "working set MiB",round(run["workingSet"]/2**20))
        for key in ["single","dual","batches"]:
            describe(key,run[key])
    data=read("overlay")
    print("overlay import",data["import"])
    for i,k in enumerate(["Rust", "Rust + sim"]):
        describe(k,[r[i] for r in data["times"][1:]])
    checks=read("overlay-ui")
    print("cold overlay",checks[0])
    for key in ("fast","exact","frame"):
        describe(key,[r[key] for r in checks[1:]])
    root=Path("../PoEEngine-Trade")
    for p in [LOCAL/"headless",root/"extension",root/"dist/pob-lab",root/"dist/pob-native"]:
        print(p, size(p),"MiB")
    native = trade("native")
    assert trade("wasm") == native
    shared = trade("shared")
    # Shared mode stays on the Overlay attack export throughout. The other
    # runners finish on the minion build. Verify each batch against its own XML.
    assert sum((shared & native).values()) == 457
    for name,records in [("attack",shared-native),("minion",native-shared)]:
        rings = [json.loads(k) for k,n in records.items() for _ in range(n)
                 if "Storm Band" in json.loads(k)[0] and "% to Fire Resistance" in json.loads(k)[0]]
        assert len(rings)==150
        host = Host()
        try:
            assert host.run(xml=(LOCAL/(name+".xml")).read_text(encoding="utf-8"))[0]["base"] == rings[0][1]
            for item,base,changes in rings:
                ref,_ = host.run(item=item, reference=True)
                assert ref == {"base":base,"changes":changes}
        finally:
            host.close()
    print("457 common connected-mode records match, plus 150 dual-slot rows per build verified independently")
    print("621 item + baseline + slot output records match, including multiplicity")
