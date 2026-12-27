#!/usr/bin/env python3
"""Extract compact PoE2 crafting mod pools, minimum ilvl thresholds, and relative
slot hit weights (`data/craft_pools.json`) directly from PoB2's `ModItem.lua`.

Used by `craft_guide.rs` to show exact Prefix/Suffix mod pools, minimum ilvl
targets, and realistic slam hit odds for each PoE2 item category.
"""

from __future__ import annotations

import argparse
import json
import re
from collections import defaultdict
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

# Map Trade2 item category -> matching PoB2 ModItem weightKey tags
CATEGORY_WEIGHT_KEYS: dict[str, set[str]] = {
    "armour.chest": {"body_armour", "armour", "str_armour", "dex_armour", "int_armour", "str_dex_armour", "dex_int_armour", "str_int_armour", "str_dex_int_armour"},
    "armour.helmet": {"helmet", "armour", "str_armour", "dex_armour", "int_armour", "dex_int_armour", "str_dex_int_armour"},
    "armour.gloves": {"gloves", "armour", "str_armour", "dex_armour", "int_armour", "str_dex_armour", "str_dex_int_armour"},
    "armour.boots": {"boots", "armour", "str_armour", "dex_armour", "int_armour", "dex_int_armour", "str_dex_int_armour"},
    "armour.shield": {"shield", "str_shield", "str_dex_shield", "str_int_shield", "armour"},
    "armour.buckler": {"buckler", "dex_shield", "armour"},
    "armour.focus": {"focus", "int_armour", "armour"},
    "armour.quiver": {"quiver"},
    "accessory.ring": {"ring"},
    "accessory.amulet": {"amulet"},
    "accessory.belt": {"belt"},
    "weapon.bow": {"bow", "two_hand_weapon", "ranged", "weapon"},
    "weapon.crossbow": {"crossbow", "two_hand_weapon", "ranged", "weapon"},
    "weapon.wand": {"wand", "one_hand_weapon", "weapon"},
    "weapon.staff": {"staff", "two_hand_weapon", "weapon"},
    "weapon.sceptre": {"sceptre", "one_hand_weapon", "weapon"},
    "weapon.warstaff": {"warstaff", "two_hand_weapon", "weapon"},
    "weapon.spear": {"spear", "one_hand_weapon", "weapon"},
    "weapon.onesword": {"sword", "one_hand_weapon", "weapon"},
    "weapon.twosword": {"sword", "two_hand_weapon", "weapon"},
    "weapon.onemace": {"mace", "one_hand_weapon", "weapon"},
    "weapon.twomace": {"mace", "two_hand_weapon", "weapon"},
    "weapon.oneaxe": {"axe", "one_hand_weapon", "weapon"},
    "weapon.twoaxe": {"axe", "two_hand_weapon", "weapon"},
    "weapon.dagger": {"dagger", "one_hand_weapon", "weapon"},
    "weapon.claw": {"claw", "one_hand_weapon", "weapon"},
    "weapon.flail": {"flail", "one_hand_weapon", "weapon"},
    "weapon.talisman": {"talisman", "two_hand_weapon", "weapon"},
    "weapon.trap": {"trap", "two_hand_weapon", "weapon"},
}

LINE_RE = re.compile(
    r'^\s*\["([^"]+)"\]\s*=\s*\{\s*type\s*=\s*"(Prefix|Suffix)"\s*,\s*affix\s*=\s*"([^"]*)"\s*,\s*"([^"]+)"'
)
LEVEL_RE = re.compile(r'\blevel\s*=\s*(\d+)')
GROUP_RE = re.compile(r'\bgroup\s*=\s*"([^"]+)"')
WKEY_RE = re.compile(r'\bweightKey\s*=\s*\{([^}]*)\}')
WVAL_RE = re.compile(r'\bweightVal\s*=\s*\{([^}]*)\}')
TAGS_RE = re.compile(r'\bmodTags\s*=\s*\{([^}]*)\}')


def parse_mod_item_lua(lua_path: Path) -> list[dict[str, Any]]:
    mods: list[dict[str, Any]] = []
    for raw_line in lua_path.read_text(encoding="utf-8", errors="ignore").splitlines():
        m = LINE_RE.match(raw_line)
        if not m:
            continue
        mod_id, slot_type, affix_name, stat_text = m.groups()
        lvl_m = LEVEL_RE.search(raw_line)
        grp_m = GROUP_RE.search(raw_line)
        wk_m = WKEY_RE.search(raw_line)
        wv_m = WVAL_RE.search(raw_line)
        tg_m = TAGS_RE.search(raw_line)
        if not (lvl_m and grp_m and wk_m and wv_m):
            continue
        keys = re.findall(r'"([^"]+)"', wk_m.group(1))
        vals = [int(x) for x in re.findall(r'\d+', wv_m.group(1))]
        weights = {k: v for k, v in zip(keys, vals) if v > 0}
        tags = re.findall(r'"([^"]+)"', tg_m.group(1)) if tg_m else []
        mods.append(
            {
                "id": mod_id,
                "slot": slot_type.lower(),
                "affix": affix_name,
                "text": stat_text,
                "level": int(lvl_m.group(1)),
                "group": grp_m.group(1),
                "weights": weights,
                "tags": tags,
            }
        )
    return mods


def build_craft_pools(mods: list[dict[str, Any]]) -> dict[str, Any]:
    categories_out: dict[str, Any] = {}

    for cat, match_keys in CATEGORY_WEIGHT_KEYS.items():
        slot_groups: dict[str, dict[str, list[dict[str, Any]]]] = {
            "prefix": defaultdict(list),
            "suffix": defaultdict(list),
        }
        for md in mods:
            # First matching weightKey with weight > 0
            w = 0
            for k, val in md["weights"].items():
                if k in match_keys and val > 0:
                    w = val
                    break
            if w <= 0:
                continue
            slot_groups[md["slot"]][md["group"]].append({**md, "cat_weight": w})

        cat_entry: dict[str, Any] = {"prefix": [], "suffix": [], "recommended_ilvl": 82}
        max_top_ilvl = 75

        for slot_name in ("prefix", "suffix"):
            group_rows: list[dict[str, Any]] = []
            for grp, rows in slot_groups[slot_name].items():
                rows.sort(key=lambda r: r["level"])
                top = rows[-1]
                t2 = rows[-2] if len(rows) >= 2 else top
                total_w = sum(r["cat_weight"] for r in rows)
                top2_w = sum(r["cat_weight"] for r in rows[-2:])
                if top["level"] <= 84:
                    max_top_ilvl = max(max_top_ilvl, top["level"])
                group_rows.append(
                    {
                        "group": grp,
                        "best_text": top["text"],
                        "best_affix": top["affix"],
                        "tier_count": len(rows),
                        "min_ilvl_t1": top["level"],
                        "min_ilvl_t2": t2["level"],
                        "total_weight": total_w,
                        "top2_weight": top2_w,
                        "tags": top["tags"][:4],
                    }
                )
            group_rows.sort(key=lambda g: (-g["total_weight"], g["group"]))
            cat_entry[slot_name] = group_rows[:24]
        cat_entry["recommended_ilvl"] = min(82, max(75, max_top_ilvl))
        categories_out[cat] = cat_entry

    return {
        "schema_version": 1,
        "source": "PathOfBuilding-PoE2 ModItem.lua",
        "generated_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "categories": categories_out,
    }


def main() -> int:
    ap = argparse.ArgumentParser(description="Export PoE2 crafting mod pools from ModItem.lua")
    ap.add_argument("--input", required=True, type=Path, help="Path to ModItem.lua")
    ap.add_argument("--output", required=True, type=Path, help="Destination craft_pools.json")
    args = ap.parse_args()
    mods = parse_mod_item_lua(args.input)
    pools = build_craft_pools(mods)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(pools, indent=2) + "\n", encoding="utf-8")
    print(f"Parsed {len(mods)} ModItem rows into {len(pools['categories'])} crafting categories -> {args.output}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
