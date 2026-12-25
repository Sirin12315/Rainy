import argparse
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
NAMES_FILE = ROOT / "crates" / "rainy-core" / "data" / "unit_names.json"
EQUIPS_FILE = ROOT.parent / "unit_equips.json"


def load_loc(path):
    text = path.read_text(encoding="utf-8-sig")
    out = {}
    for rec in text.split("[i2t]"):
        rec = rec.strip("\r\n")
        if "=" not in rec:
            continue
        k, v = rec.split("=", 1)
        out[k.strip()] = v
    return out


def find_title_data(data_dir):
    cands = sorted(p for p in data_dir.glob("TitleData*.json") if "diff" not in p.name.lower())
    if not cands:
        raise SystemExit("no TitleData*.json in " + str(data_dir))
    return cands[-1]


def strip_prefix(s):
    return re.sub(r"\[[^\]]*\]", "", s, count=1) if s.startswith("[") else s


def build_names(lang_dir):
    zh = load_loc(lang_dir / "LangSource__Chinese.loc")
    en = load_loc(lang_dir / "LangSource__English.loc")
    out = {}
    for k, z in zh.items():
        if not (k.startswith("Ships/") or k.startswith("Subsystems/")):
            continue
        rn = k.split("/", 1)[1].strip()
        if not rn or rn.endswith("Desc"):
            continue
        e = en.get(k)
        if e is None:
            continue
        if k.startswith("Ships/"):
            out["ships/" + rn.lower()] = [strip_prefix(z), e]
        else:
            out["air/" + rn.lower()] = [z, e]
    return dict(sorted(out.items()))


def build_equips(td, subs):
    out = {}
    for ucat, suffix, is_ship in (
        ("ships", "", True),
        ("fighters", "_fighter", False),
        ("helicopters", "_helicopter", False),
    ):
        arr = td["ships"] if ucat == "ships" else td["aircrafts" if ucat == "fighters" else "helicopters"]
        for e in arr:
            rows = []
            for h in e.get("hardpoints") or []:
                if is_ship and str(h.get("customizable", "")).lower() != "false":
                    continue
                item = h.get("defaultItem") or ""
                if not item:
                    continue
                s = subs.get(item, {})
                rows.append({"i": int(h.get("index", 0)), "item": item, "name": s.get("name", ""), "bt": s.get("balanceType", "")})
            if rows:
                out[f"{ucat}__{e['resourceName'].lower()}{suffix}"] = rows
    return {k: out[k] for k in sorted(out)}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("data_dir")
    ap.add_argument("--write", action="store_true")
    ap.add_argument("--equips", default=str(EQUIPS_FILE))
    ap.add_argument("--lang", default=None)
    args = ap.parse_args()

    data_dir = Path(args.data_dir)
    lang_dir = Path(args.lang) if args.lang else data_dir / "lang"
    names = build_names(lang_dir)
    td_path = find_title_data(data_dir)
    td = json.loads(td_path.read_text(encoding="utf-8"))
    subs = {s["resourceName"]: s for s in td["subsystems"]}
    equips = build_equips(td, subs)

    old_eq = json.loads(Path(args.equips).read_text(encoding="utf-8")).get("units", {}) if Path(args.equips).is_file() else {}
    old_names = json.loads(NAMES_FILE.read_text(encoding="utf-8")) if NAMES_FILE.is_file() else {}

    print(f"title_data={td_path.name} names {len(old_names)} -> {len(names)} equips {len(old_eq)} -> {len(equips)}")
    print("  eq_added", [k for k in equips if k not in old_eq])
    print("  eq_removed", [k for k in old_eq if k not in equips])
    print("  eq_updated", [k for k in old_eq if k in equips and old_eq[k] != equips[k]])

    if args.write:
        NAMES_FILE.write_text(json.dumps(names, ensure_ascii=False, sort_keys=True), encoding="utf-8", newline="")
        eq_out = {"ver": 1, "units": equips}
        Path(args.equips).write_text(json.dumps(eq_out, ensure_ascii=False, separators=(",", ":")), encoding="utf-8", newline="")
        print("written:", NAMES_FILE, len(NAMES_FILE.read_bytes()))
        print("written:", args.equips, len(Path(args.equips).read_bytes()))


if __name__ == "__main__":
    main()
