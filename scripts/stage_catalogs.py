"""Stage meaningful cloud catalog changes without releasing on export timestamps."""
import json
from pathlib import Path
import re
import sys
import tomllib


def read(path):
    return json.loads(path.read_text(encoding="utf-8-sig"))


def stage(data, generated, engine_version, engine_sha, pob_sha):
    if not all(re.fullmatch("[0-9a-f]{40}", sha) for sha in (engine_sha, pob_sha)):
        raise ValueError("Expected complete source commit IDs")
    for name, field in (("meta_builds.json", "archetypes"), ("craft_pools.json", "categories")):
        target = data / name
        previous, candidate = read(target), read(generated / name)
        if not candidate.get(field):
            raise ValueError(f"Empty catalog: {name}")
        previous.pop("generated_at", None)
        candidate.pop("generated_at", None)
        if previous != candidate:
            target.write_bytes((generated / name).read_bytes())

    # Keep webGeneratedAt and any other provenance owned by the web sync.
    path = data / "sync_state.json"
    previous = read(path)
    state = dict(previous, engineVersion=engine_version, engineCommit=engine_sha, pob2Commit=pob_sha)
    if state != previous:
        path.write_text(json.dumps(state, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    engine = Path("Pathofexile2BuildEngine/pyproject.toml")
    version = tomllib.loads(engine.read_text(encoding="utf-8"))["project"]["version"]
    stage(Path(__file__).resolve().parents[1] / "data", Path("generated"), version, *sys.argv[1:])
