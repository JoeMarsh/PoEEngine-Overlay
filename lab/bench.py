"""Local measurements. Run from Overlay root after prepare.py."""
import json
from pathlib import Path
import subprocess
import sys
import time
from statistics import median
from math import ceil

LOCAL = Path(".local")
AMULET = "Item Class: Amulets\nRarity: Rare\nStorm Torc\nGold Amulet\n--------\nItem Level: 80\n--------\n"
CASES = {
    "rare": AMULET + "+80 to maximum Life\n+30% to Fire Resistance",
    "advanced": AMULET + '{ Prefix Modifier "Healthy" (Tier: 3) — Life }\n+80(75-89) to maximum Life\n+30% to Fire Resistance',
    "gem": AMULET + "+2 to Level of all Spell Skills\n18% increased Cast Speed\n+20 to Intelligence",
    "minion": AMULET + "+2 to Level of all Minion Skills\n+30 to Spirit",
    "dual": "Rarity: Rare\nStorm Band\nGold Ring\n--------\nAdds 10 to 30 Lightning Damage to Attacks\n+80 to maximum Life",
    "unique": "Rarity: Unique\nCall of the Brotherhood\nTopaz Ring\n--------\n+25% to Lightning Resistance (implicit)\n--------\n100% of Lightning Damage Converted to Cold Damage\n+15 to Intelligence\n30% increased Mana Regeneration Rate\n25% increased Freeze Buildup",
    "weapon": "Item Class: Crossbows\nRarity: Rare\nStorm Launcher\nElegant Crossbow\n--------\nQuality: +20% (augmented)\n--------\nItem Level: 80\n--------\n125% increased Physical Damage\nAdds 15 to 25 Physical Damage\n15% increased Attack Speed",
    "unknown": AMULET + "Grants 12 nonsense tokens",
    "missing": "Rarity: Rare\nStorm Band\nGold Ring",
    "invalid": "not gear",
}


def summary(a):
    s = sorted(a)
    return [round(x, 3) for x in (median(s), s[ceil(.95*len(s))-1], max(s))]


class Host:
    def __init__(self):
        self.p = subprocess.Popen([sys.executable, "-I", "lab/host.py"], stdin=-1, stdout=-1)

    def run(self, **args):
        t = time.perf_counter()
        self.p.stdin.write(json.dumps(args).encode()+b"\n")
        self.p.stdin.flush()
        for line in self.p.stdout:
            if line.startswith(b"@pob "):
                val = json.loads(line[5:])
                return val, (time.perf_counter()-t)*1000
        raise RuntimeError("child exited")

    def close(self):
        self.p.stdin.close()
        self.p.wait(timeout=10)


if __name__ == "__main__":
    report = {}
    batch = [AMULET + f"+{n} to maximum Life\n+30% to Fire Resistance" for n in range(25, 175)]
    for name in ("attack", "spell", "minion"):
        xml = (LOCAL/(name+".xml")).read_text(encoding="utf-8")
        start = time.perf_counter()
        w = Host()
        first, _ = w.run(xml=xml, item=CASES["rare"])
        cold = (time.perf_counter()-start)*1000
        print(name, "cold", round(cold),first, flush=True)
        baseline, warm_load = w.run(xml=xml)
        cases, times = {}, []
        for label, item in CASES.items():
            val, elapsed = w.run(item=item)
            if val.get("changes"):
                ref, _ = w.run(item=item, reference=True)
                if ref != val:
                    print("DIFF",name,label,ref,val,flush=True)
                assert ref == val
            cases[label] = val
            print(label, round(elapsed,2), val.get("error",len(val.get("changes",[]))),flush=True)
        assert cases["rare"] == cases["advanced"]
        assert len(cases["dual"]["changes"]) == 2
        assert w.run(item=CASES["dual"],slot="Ring 2")[0]["changes"] == cases["dual"]["changes"][1:]
        assert w.run(item=CASES["dual"],slot="Helmet")[0].get("error")
        assert not any(cases[k].get("changes") for k in ("invalid","missing","unknown"))
        assert w.run(item=CASES["rare"])[0] == first
        sums = []
        for i in range(0,150,50):
            for text in batch[i:i+50]:
                val, ms = w.run(item=text)
                assert val.get("changes"), val
                times.append(ms)
            sums.append(round(sum(times[-50:]),2))
        dual = [w.run(item=CASES["dual"]+f"\n+{n}% to Fire Resistance")[1] for n in range(10,40)]
        print(name, "warm load",warm_load,"single",summary(times),"dual",summary(dual),"50",sums,flush=True)
        working_set = int(subprocess.check_output(["powershell.exe","-NoProfile","-Command",
            f"(Get-Process -Id {w.p.pid}).WorkingSet64"]))
        report[name] = dict(cold=cold, reload=warm_load, cases=cases, single=times, dual=dual, batches=sums, workingSet=working_set)
        assert w.run(xml="<PathOfBuilding2/>")[0].get("error")
        assert w.run(item=CASES["rare"])[0].get("error")
        w.close()
        (LOCAL/"reference.json").write_text(json.dumps(report))
    (LOCAL/"items.json").write_text(json.dumps(dict(cases=CASES, batch=batch)))
