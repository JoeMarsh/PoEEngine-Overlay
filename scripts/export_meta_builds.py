#!/usr/bin/env python3
"""Export a compact offline Known Meta Build stat-weight catalog (`meta_builds.json`)
from a public `poeengine.com` `builds_index.json` export.

Contains ONLY aggregate archetype stat weights, weapon categories, and public unique
references (zero private player data, zero raw builds, zero share codes).
"""

from __future__ import annotations

import argparse
import json
from collections import defaultdict
from datetime import datetime, timezone
from pathlib import Path
from typing import Any


def weapon_to_categories(weapon_type: str) -> list[str]:
    w = (weapon_type or "").strip().lower()
    # Order matters: check specific names before substrings (crossbow before bow, quarterstaff before staff)
    ordered = [
        ("quarterstaff", ["weapon.warstaff"]),
        ("crossbow", ["weapon.crossbow"]),
        ("two hand mace", ["weapon.twomace"]),
        ("one hand mace", ["weapon.onemace", "armour.shield"]),
        ("two hand sword", ["weapon.twosword"]),
        ("one hand sword", ["weapon.onesword", "armour.shield"]),
        ("two hand axe", ["weapon.twoaxe"]),
        ("one hand axe", ["weapon.oneaxe", "armour.shield"]),
        ("wand", ["weapon.wand", "armour.focus"]),
        ("sceptre", ["weapon.sceptre", "armour.shield"]),
        ("staff", ["weapon.staff"]),
        ("bow", ["weapon.bow", "armour.quiver"]),
        ("spear", ["weapon.spear", "armour.buckler", "armour.shield"]),
        ("flail", ["weapon.flail", "armour.shield"]),
        ("talisman", ["weapon.talisman"]),
        ("trap", ["weapon.trap"]),
        ("mace", ["weapon.onemace", "weapon.twomace"]),
        ("sword", ["weapon.onesword", "weapon.twosword"]),
        ("axe", ["weapon.oneaxe", "weapon.twoaxe"]),
        ("dagger", ["weapon.dagger"]),
        ("claw", ["weapon.claw"]),
    ]
    for key, cats in ordered:
        if key in w:
            return cats
    return []


def derive_stat_weights(build: dict[str, Any]) -> dict[str, float]:
    defense = str(build.get("defenseProfile") or "").lower()
    offense = str(build.get("offenseProfile") or "").lower()
    weapon = str(build.get("weaponType") or "").lower()
    elem = str((build.get("skillGeometry") or {}).get("element") or "").lower()
    crit_chance = float(build.get("critChance") or 0.0)
    spirit = float(build.get("spirit") or 0.0)
    mana_regen = float(build.get("manaRegen") or 0.0)

    weights: dict[str, float] = {
        "ele_res": 1.0,
        "chaos_res": 1.15,
        "move_speed": 1.25,
        "all_attrs": 0.45,
    }

    # Defense axis
    if "ci" in defense or defense == "es":
        weights["es"] = 1.65
        weights["life"] = 0.0
        weights["chaos_res"] = 0.0 if "ci" in defense else 1.2
    elif "es" in defense:
        weights["es"] = 1.35
        weights["life"] = 1.0
    elif "evasion" in defense or "ev" in defense:
        weights["life"] = 1.35
        weights["evasion"] = 1.15
    elif "armour" in defense or "armor" in defense:
        weights["life"] = 1.35
        weights["armour"] = 1.1
    else:
        weights["life"] = 1.3

    # Offense axis
    is_caster = any(k in weapon for k in ("wand", "staff", "sceptre")) and "quarterstaff" not in weapon
    is_minion = "minion" in offense or bool(build.get("skillMinionName"))

    if is_minion:
        weights["lvl_minion"] = 2.6
        weights["spirit"] = 1.9
        weights["minion_damage"] = 1.5
    elif is_caster:
        weights["lvl_spell"] = 2.4
        weights["spell_damage"] = 1.3
        weights["cast_speed"] = 1.45
        if mana_regen >= 120:
            weights["mana"] = 1.15
            weights["mana_regen"] = 1.25
    else:
        weights["weapon_dps"] = 1.8
        weights["attack_speed"] = 1.35
        weights["flat_attack_damage"] = 1.3
        if "bow" in weapon or "crossbow" in weapon or "spear" in weapon:
            weights["lvl_projectile"] = 2.1
        else:
            weights["lvl_melee"] = 2.0

    if "crit" in offense or crit_chance >= 20.0:
        weights["crit_chance"] = 1.25
        weights["crit_damage"] = 1.45

    if "chaos" in elem or "chaos_dot" in offense:
        weights["chaos_damage"] = 1.4
    elif "lightning" in elem:
        weights["lightning_damage"] = 1.25
    elif "cold" in elem:
        weights["cold_damage"] = 1.25
    elif "fire" in elem:
        weights["fire_damage"] = 1.25
    elif "physical" in elem or "bleed" in offense:
        weights["phys_damage"] = 1.3

    if spirit >= 150:
        weights["spirit"] = max(weights.get("spirit", 0.0), 1.4)

    return {k: round(v, 2) for k, v in sorted(weights.items()) if v > 0}


def export_catalog(input_path: Path, output_path: Path, top_n: int = 36) -> dict[str, Any]:
    raw = json.loads(input_path.read_text(encoding="utf-8"))
    builds_map = raw.get("builds", raw) if isinstance(raw, dict) else {}
    entries = list(builds_map.values()) if isinstance(builds_map, dict) else list(builds_map)

    # Prefer unified endgame builds sorted by endgameScore, ensuring weapon/archetype diversity
    entries = [
        b
        for b in entries
        if isinstance(b, dict)
        and not str(b.get("id") or "").startswith(
            ("league_start_", "1b_", "hc_", "starter_", "ssf_", "mid_")
        )
    ] or entries
    entries.sort(key=lambda b: float(b.get("endgameScore") or b.get("fitness") or 0.0), reverse=True)

    archetypes: list[dict[str, Any]] = []
    seen_keys: set[tuple[str, str, str]] = set()
    skill_counts: dict[str, int] = defaultdict(int)
    unique_builds: dict[str, dict[str, Any]] = {}

    for b in entries:
        asc = str(b.get("ascendancy") or "").strip()
        skill = str(b.get("mainSkill") or "").strip()
        if not asc or not skill:
            continue

        # Aggregate popular meta uniques across all viable builds
        for u in b.get("uniques") or []:
            uname = str(u.get("name") or "").strip()
            if not uname:
                continue
            rec = unique_builds.setdefault(
                uname,
                {
                    "name": uname,
                    "slot": str(u.get("slot") or ""),
                    "est_divines": float(u.get("divines") or 0.0),
                    "builds": [],
                },
            )
            label = f"{asc} {skill}"
            if label not in rec["builds"] and len(rec["builds"]) < 5:
                rec["builds"].append(label)
            rec["est_divines"] = max(rec["est_divines"], float(u.get("divines") or 0.0))

        dedup = (
            str(b.get("defenseProfile") or ""),
            str(b.get("weaponType") or ""),
            skill.lower(),
        )
        if dedup in seen_keys or skill_counts[skill.lower()] >= 2 or len(archetypes) >= top_n:
            continue
        seen_keys.add(dedup)
        skill_counts[skill.lower()] += 1

        archetypes.append(
            {
                "id": str(b.get("id") or f"{asc}_{skill}".lower().replace(" ", "_")),
                "name": f"{asc} {skill}",
                "ascendancy": asc,
                "main_skill": skill,
                "defense_profile": str(b.get("defenseProfile") or "life"),
                "offense_profile": str(b.get("offenseProfile") or "hit"),
                "weapon_categories": weapon_to_categories(str(b.get("weaponType") or "")),
                "popularity_weight": round(
                    min(1.5, max(0.7, float(b.get("endgameScore") or 50.0) / 55.0)), 2
                ),
                "stat_weights": derive_stat_weights(b),
            }
        )

    meta_uniques = sorted(
        unique_builds.values(),
        key=lambda u: (len(u["builds"]), u["est_divines"]),
        reverse=True,
    )[:120]

    catalog = {
        "schema_version": 1,
        "source": "poeengine.com",
        "generated_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "archetypes": archetypes,
        "meta_uniques": meta_uniques,
    }
    output_path.parent.mkdir(parents=True, exist_ok=True)
    output_path.write_text(json.dumps(catalog, indent=2) + "\n", encoding="utf-8")
    return catalog


def main() -> int:
    ap = argparse.ArgumentParser(description="Export compact offline meta_builds.json from builds_index.json")
    ap.add_argument("--input", required=True, type=Path, help="Path to builds_index.json")
    ap.add_argument("--output", required=True, type=Path, help="Destination path for meta_builds.json")
    ap.add_argument("--top", type=int, default=36, help="Max archetype rows to export (default 36)")
    args = ap.parse_args()
    cat = export_catalog(args.input, args.output, top_n=args.top)
    print(
        f"Exported {len(cat['archetypes'])} meta archetypes and "
        f"{len(cat['meta_uniques'])} meta uniques to {args.output}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
