import argparse
import json
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
OUT_FILE = ROOT / "crates" / "rainy-core" / "data" / "decals.json"

# 游戏内贴花：197 个独立资源包，每个含 1 张 512x512 DXT5 mip10 贴图（流式切片 349552 字节）。
# 这个脚本扫描 w64 下所有贴花包，用 rainy-spike probe 读出贴图名 / path id / 流式文件名，
# 再配上语言包里的中英文名，生成 rainy-core 内嵌的静态清单（不读 TitleData）。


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


def find_bundles(w64):
    out = []
    for p in w64.iterdir():
        n = p.name.lower()
        if p.is_file() and n.endswith(".bundle") and "decals_decal_" in n:
            out.append(p.name)
    return sorted(out)


def parse_probe(text):
    info = {}
    for raw in text.splitlines():
        line = raw.strip()
        m = re.match(r"TEX pid=(-?\d+) name=(\S+) (\d+)x(\d+)", line)
        if m and "tex" not in info:
            info["tex"] = {
                "pid": int(m.group(1)),
                "name": m.group(2),
                "w": int(m.group(3)),
                "h": int(m.group(4)),
            }
            continue
        m = re.match(
            r"TEXINFO fmt=(\d+)(?:\((\w+)\))? mips=(\d+) stream=(\S+) off=(\d+) size=(\d+) writable=(\w+)",
            line,
        )
        if m and "texinfo" not in info:
            stream = m.group(4)
            info["texinfo"] = {
                "fmt": int(m.group(1)),
                "mips": int(m.group(3)),
                "ress": stream.replace("\\", "/").rsplit("/", 1)[-1],
                "off": int(m.group(5)),
                "size": int(m.group(6)),
                "writable": m.group(7).lower() == "true",
            }
    if "tex" not in info or "texinfo" not in info:
        raise ValueError("probe 输出缺少 TEX / TEXINFO")
    return info


def probe_one(spike, w64, bundle):
    r = subprocess.run(
        [str(spike), "probe", str(w64), bundle],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if r.returncode != 0:
        raise RuntimeError(f"probe 失败 {bundle}: {r.stderr.strip() or r.stdout.strip()}")
    return parse_probe(r.stdout)


def build(w64, lang_dir, spike, probe_file, cache):
    zh = load_loc(lang_dir / "LangSource__Chinese.loc")
    en = load_loc(lang_dir / "LangSource__English.loc")
    bundles = find_bundles(w64)
    rows = []
    bad = []
    for b in bundles:
        if probe_file is not None:
            key = "PROBE " + b
            hit = None
            for k, v in probe_file.items():
                if k.lower() == key.lower():
                    hit = v
                    break
            if hit is None:
                raise RuntimeError(f"probe 缓存里没有 {b}")
            info = parse_probe(hit)
        elif cache is not None and b in cache:
            info = cache[b]
        else:
            info = probe_one(spike, w64, b)
            if cache is not None:
                cache[b] = info
        tex, ti = info["tex"], info["texinfo"]
        row = {
            "name": tex["name"],
            "zh": zh.get("Decals/" + tex["name"], ""),
            "en": en.get("Decals/" + tex["name"], ""),
            "bundle": b,
            "pid": tex["pid"],
            "ress": ti["ress"],
        }
        rows.append((row, tex, ti))
    for row, tex, ti in rows:
        if (tex["w"], tex["h"], ti["fmt"], ti["mips"], ti["off"], ti["size"], ti["writable"]) != (
            512, 512, 12, 10, 0, 349552, True,
        ):
            bad.append(row["name"])
    rows.sort(key=lambda x: x[0]["name"])
    out = []
    missing_zh = []
    for row, _, _ in rows:
        if not row["zh"]:
            missing_zh.append(row["name"])
            row["zh"] = row["en"] or row["name"]
        if not row["en"]:
            row["en"] = row["zh"] or row["name"]
        out.append(row)
    return out, bad, missing_zh


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--w64", required=True)
    ap.add_argument("--lang", required=True)
    ap.add_argument("--spike", default="")
    ap.add_argument("--probe-file", default="")
    ap.add_argument("--write", action="store_true")
    args = ap.parse_args()

    probe_file = None
    if args.probe_file:
        probe_file = {}
        for line in Path(args.probe_file).read_text(encoding="utf-8").splitlines():
            parts = [x for x in line.split("|") if x]
            if len(parts) < 2:
                continue
            probe_file["PROBE " + parts[0]] = "\n".join(parts[1:])

    decals, bad, missing_zh = build(
        Path(args.w64),
        Path(args.lang),
        args.spike,
        probe_file,
        None,
    )
    print(f"decals={len(decals)} bad_spec={len(bad)} missing_zh={len(missing_zh)}")
    if bad:
        print("  bad:", bad[:10])
    if missing_zh:
        print("  missing_zh:", missing_zh)
    print("  sample:", json.dumps(decals[:2], ensure_ascii=False))
    if args.write:
        data = {"ver": 1, "decals": decals}
        txt = json.dumps(data, ensure_ascii=False, separators=(",", ":")) + "\n"
        OUT_FILE.write_text(txt, encoding="utf-8", newline="\n")
        print("written:", OUT_FILE, len(OUT_FILE.read_bytes()))


if __name__ == "__main__":
    main()
