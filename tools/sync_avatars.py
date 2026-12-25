import argparse
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
OUT_FILE = ROOT / "crates" / "rainy-core" / "data" / "avatars.json"

# 游戏内头像：两张精灵图集包。
#   W = contentseparated2_assets_content_textures_sprites_avatars.spriteatlas.bundle
#       579 个 512x512 精灵（<resourceName>_Widget，另 1 个裸名），65 页 DXT1 mip1（64 张 2048x2048 + 1 张 2048x512），
#       每页 3x3 共 9 个头像，全不透明 —— 大厅 / 资料里的大头像。
#   I = contentseparated2_assets_content_textures_sprites_avataricons.spriteatlas.bundle
#       580 个精灵（578 个 <resourceName> + 2 个 AvatarPortraitBevelTexture_*），24 页 BC7 mip1
#       （23 张 2048x2048 + 1 张 1024x1024），每页 5x5 共 25 个图标，约 376x376 圆角带透明 —— 头像列表小图标。
# 这个脚本读取两张图集 + TitleData 的 avatars 列表 + 语言包，生成 rainy-core 内嵌的静态清单（不读 TitleData 数值）。

W_BUNDLE = "contentseparated2_assets_content_textures_sprites_avatars.spriteatlas.bundle"
I_BUNDLE = "contentseparated2_assets_content_textures_sprites_avataricons.spriteatlas.bundle"
I_SPRITE = 375.84778
BEVEL_PREFIX = "AvatarPortraitBevelTexture_"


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


def load_atlas(w64, bundle, unity_version):
    import UnityPy

    UnityPy.config.FALLBACK_UNITY_VERSION = unity_version
    env = UnityPy.load(str(Path(w64) / bundle))
    tex = {}
    sprites = {}
    atlas = None
    for o in env.objects:
        if o.type.name == "Texture2D":
            d = o.read()
            res = str(d.m_StreamData.path).replace("\\", "/").rsplit("/", 1)[-1]
            tex[o.path_id] = {
                "name": d.m_Name,
                "w": int(d.m_Width),
                "h": int(d.m_Height),
                "fmt": int(d.m_TextureFormat),
                "mips": int(d.m_MipCount),
                "off": int(d.m_StreamData.offset),
                "size": int(d.m_StreamData.size),
                "ress": res,
            }
        elif o.type.name == "SpriteAtlas":
            atlas = o.read()
        elif o.type.name == "Sprite":
            d = o.read()
            sprites[d.m_Name] = d
    if atlas is None:
        raise RuntimeError(f"{bundle} 里没有 SpriteAtlas")
    rmap = {}
    for k, v in atlas.m_RenderDataMap:
        g = k[0]
        rmap[(g.data_0_, g.data_1_, g.data_2_, g.data_3_, k[1])] = v
    out = {}
    for n, s in sprites.items():
        g, lid = s.m_RenderDataKey
        v = rmap.get((g.data_0_, g.data_1_, g.data_2_, g.data_3_, lid))
        if v is None:
            continue
        r = v.textureRect
        out[n] = {
            "pid": int(v.texture.path_id),
            "x": float(r.x),
            "y": float(r.y),
            "w": float(r.width),
            "h": float(r.height),
        }
    return tex, out


def build(w64, titledata, lang_dir, unity_version):
    td = json.loads(Path(titledata).read_text(encoding="utf-8"))
    zh = load_loc(Path(lang_dir) / "LangSource__Chinese.loc")
    en = load_loc(Path(lang_dir) / "LangSource__English.loc")
    w_tex, w_sp = load_atlas(w64, W_BUNDLE, unity_version)
    i_tex, i_sp = load_atlas(w64, I_BUNDLE, unity_version)

    pages = {}
    rows = []
    unmatched = []
    missing_name = []
    bad = []
    for a in td["avatars"]:
        n = a["resourceName"]
        ws = w_sp.get(n + "_Widget") or w_sp.get(n)
        ic = i_sp.get(n)
        if ws is None or ic is None:
            unmatched.append(n)
            continue
        if abs(ws["w"] - 512) > 1e-6 or abs(ws["h"] - 512) > 1e-6:
            bad.append((n, "W size", ws))
        if abs(ws["x"] - round(ws["x"])) > 1e-6 or abs(ws["y"] - round(ws["y"])) > 1e-6:
            bad.append((n, "W offset", ws))
        if abs(ic["w"] - I_SPRITE) > 0.01 or abs(ic["h"] - I_SPRITE) > 0.01:
            bad.append((n, "I size", ic))
        wt = w_tex.get(ws["pid"])
        it = i_tex.get(ic["pid"])
        if wt is None or it is None:
            bad.append((n, "missing texture", ws["pid"], ic["pid"]))
            continue
        for tag, t, g, bundle in (("w", wt, ws, W_BUNDLE), ("i", it, ic, I_BUNDLE)):
            key = f"{tag}_{g['pid']}"
            if key not in pages:
                pages[key] = {
                    "bundle": bundle,
                    "ress": t["ress"],
                    "off": t["off"],
                    "size": t["size"],
                    "w": t["w"],
                    "h": t["h"],
                    "fmt": t["fmt"],
                    "mips": t["mips"],
                }
            else:
                p = pages[key]
                if (p["bundle"], p["ress"], p["off"], p["size"], p["w"], p["h"], p["fmt"], p["mips"]) != (
                    bundle,
                    t["ress"],
                    t["off"],
                    t["size"],
                    t["w"],
                    t["h"],
                    t["fmt"],
                    t["mips"],
                ):
                    bad.append((n, "page meta conflict", key))
            expect = (10, 1) if tag == "w" else (25, 1)
            if (t["fmt"], t["mips"]) != expect or t["size"] != t["w"] * t["h"] // (2 if tag == "w" else 1):
                bad.append((n, f"{tag} page format", key, t["fmt"], t["mips"], t["w"], t["h"], t["size"]))
        z = zh.get("Avatar/" + n, "")
        e = en.get("Avatar/" + n, "")
        if not z or not e:
            missing_name.append(n)
        rows.append(
            {
                "n": n,
                "z": z,
                "e": e,
                "w": {"p": str(ws["pid"]), "r": [ws["x"], ws["y"], ws["w"], ws["h"]]},
                "i": {"p": str(ic["pid"]), "r": [ic["x"], ic["y"], ic["w"], ic["h"]]},
            }
        )
    rows.sort(key=lambda r: r["n"])
    bevels = sorted(k for k in i_sp if k.startswith(BEVEL_PREFIX))
    data = {"ver": 1, "pages": dict(sorted(pages.items())), "avatars": rows}
    return data, unmatched, missing_name, bad, bevels


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--w64", required=True)
    ap.add_argument("--titledata", required=True)
    ap.add_argument("--lang", required=True)
    ap.add_argument("--unity", default="2022.3.76f1")
    ap.add_argument("--write", action="store_true")
    args = ap.parse_args()

    data, unmatched, missing_name, bad, bevels = build(
        Path(args.w64), Path(args.titledata), Path(args.lang), args.unity
    )
    pages = data["pages"]
    wn = sum(1 for k in pages if k.startswith("w_"))
    inn = sum(1 for k in pages if k.startswith("i_"))
    print(f"avatars={len(data['avatars'])} pages={len(pages)} (w={wn} i={inn})")
    print(f"unmatched={len(unmatched)} missing_name={len(missing_name)} bad={len(bad)} bevels={bevels}")
    if unmatched:
        print("  unmatched sample:", unmatched[:6])
    if missing_name:
        print("  missing_name:", missing_name[:10])
    if bad:
        print("  bad:", bad[:10])
    print("  sample:", json.dumps(data["avatars"][:1], ensure_ascii=False))
    if args.write:
        if bad:
            raise SystemExit("存在异常条目，拒绝写入")
        txt = json.dumps(data, ensure_ascii=False, separators=(",", ":")) + "\n"
        OUT_FILE.write_text(txt, encoding="utf-8", newline="\n")
        print("written:", OUT_FILE, len(OUT_FILE.read_bytes()))


if __name__ == "__main__":
    main()
