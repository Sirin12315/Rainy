# Rainy · 现代战舰涂装与音频工坊

Rainy 是一个面向《现代战舰》（Modern Warships）PC 端的本地资源工坊（Tauri 2 桌面应用）：
读取本机游戏安装目录中的资源包，在本地完成贴图、贴花、头像、语音、音效的浏览、编辑与替换。

> 仅供个人学习与本地美化使用，请勿用于商业分发。游戏本体及相关资源的版权归原开发商与发行商所有；本仓库不包含游戏本体资源。

## 功能

- **贴图 · 三维**：浏览游戏单位（舰船、飞机等）的三维模型与贴图；替换贴图（含 2048 大图）、装备贴图涂装、贴花预览。
- **贴花**：替换游戏内已有贴花，保留图片原有颜色与透明；支持拖放图片、滚轮缩放、拖动移位、双击复位。
- **头像**：只替换指定头像；同时写入大厅 / 资料大头像（512×512）与头像列表小图标（沿用原图标圆角与透明轮廓）。
- **语音包**：管理语音条目，导入 / 导出 `.mwvpk` 语音包。
- **音效 / 特效**：按分类浏览游戏音效，替换并导出 `.mwspk` 音效包。
- **音频编辑**：波形显示、裁剪、试听。
- **图片编辑**：独立的图片编辑窗口，壳层在 `crates/rainy-app/ui/photocraft-editor.html`。
  该窗口需要程序目录下准备 `photocraft/` 资源目录（见下文「图片编辑」）。

写入前会自动把原页备份到 `<程序目录>/_mw_tex_backup`，界面里可以随时「还原为原版」。

## 运行环境

- Windows 10 / 11 x64
- WebView2 Runtime（Windows 11 自带；Windows 10 如缺失需安装）
- 已安装《现代战舰》PC 客户端

## 构建

需要 Rust 工具链（edition 2024，建议 1.85 及以上）：

```sh
cargo build --release -p rainy-app
```

产物为 `target/release/rainy-app.exe`，重命名为 `Rainy.exe` 放到任意目录即可运行。
调试 / 维护命令行工具：`cargo build --release -p rainy-spike`。

首次打开后，在「设置」页指定游戏目录（游戏根目录，含 `Modern Warships_Data/StreamingAssets/aa/w64`），
并在「贴图 · 三维」页建立贴图索引。

### 图片编辑（PhotoCraft）

图片编辑窗口的界面来自 PhotoCraft（ArtCraft 团队，MIT OR Apache-2.0）。
本仓库只包含 Rainy 自己的窗口壳层与桥接脚本，不包含 PhotoCraft 本体：

- 把 PhotoCraft 的 Web 构建产物放到程序目录的 `photocraft/` 子目录（与 `Rainy.exe` 同级）；
- 缺失时仅「图片编辑」功能不可用，其余功能不受影响。

## 数据清单

`crates/rainy-core/data/` 下的三份清单在编译时内嵌进程序：

| 文件 | 内容 |
|---|---|
| `avatars.json` | 头像中英文名、两张精灵图集（512 大头像 / 列表小图标）的页与格子几何 |
| `decals.json` | 贴花中英文名、资源包与贴图定位 |
| `unit_names.json` | 单位中英文名（取自语言包） |

它们由 `tools/` 下的脚本从本机游戏资源与语言包离线生成（需要 Python 3、UnityPy 1.25.4、Pillow、numpy）：

```sh
python tools/sync_game_data.py <data_dir> --write
python tools/sync_decals.py   --w64 <...>/aa/w64 --lang <lang_dir> --write
python tools/sync_avatars.py  --w64 <...>/aa/w64 --titledata <TitleData.json> --lang <lang_dir> --write
```

各脚本的参数以 `--help` 与文件头注释为准。单位挂载数据 `unit_equips.json` 由用户在本地生成并放在程序目录，不随仓库分发。

## 目录结构

```
crates/
  rainy-core/         核心库：资源包解析、贴图编解码、音频 DSP、语音/音效打包、贴花与头像替换
    data/             内嵌清单（头像 / 贴花 / 单位名）
  rainy-app/          Tauri 桌面应用：命令层、前端界面（ui/）、图标与权限配置
    ui/               index.html、css/、js/、vendor/（three.js 等）
  rainy-spike/        命令行调试工具
tools/                清单生成脚本（sync_game_data.py / sync_decals.py / sync_avatars.py）
```

## 开源协议

本项目以 **GNU General Public License v3.0** 开源，全文见 [LICENSE](LICENSE)。

第三方组件遵循其各自许可：three.js、three-mesh-bvh（MIT）、Tauri 及其依赖（见 `Cargo.lock`）。
PhotoCraft 版权归 ArtCraft 团队所有（MIT OR Apache-2.0）。

特别鸣谢：**ArtCraft 团队**。
