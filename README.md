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
- **图片编辑**：独立的图片编辑窗口，基于 PhotoCraft（已内置在程序里，下载即用），壳层在 `crates/rainy-app/ui/photocraft-editor.html`。

写入前会自动把原页备份到 `<程序目录>/_mw_tex_backup`，界面里可以随时「还原为原版」。

## 下载与安装

到 [Releases](https://github.com/Sirin12315/Rainy/releases/latest) 下载安装程序 `Rainy-Setup-0.1.0.exe`（Windows x64）：

- 按当前用户安装（无需管理员权限），默认装到 `%LOCALAPPDATA%\Programs\Rainy`，安装时可改目录；
- 写入开始菜单与桌面快捷方式，并在「设置 → 应用」里登记卸载项；
- 安装目录下的 `licenses/` 附 GPL-3.0 全文与 PhotoCraft 的许可 / 署名文件；
- 卸载只删除程序与许可文件，**保留用户数据**（`mw_voice_mod.cfg`、`_mw_*` 备份、`_rainy_images/` 等）；
- 安装程序未经代码签名，SmartScreen 可能提示「Windows 已保护你的电脑」，选择「更多信息 → 仍要运行」即可。

也可以不使用安装程序：按下文「构建」自行编译，产物重命名为 `Rainy.exe` 后单独放到任意目录即可运行（PhotoCraft 已内嵌，无需额外文件）。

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

PhotoCraft 的 Web 构建产物（WebAssembly + JS + 许可与署名文件，共 14 个文件）放在
`crates/rainy-app/photocraft/`，编译时用 `include_bytes!` 内嵌进 `Rainy.exe`，
由内部协议 `/web/*` 提供给编辑窗口，所以单独一个 exe 就能用图片编辑，不需要额外的 `photocraft/` 目录。

- 如果程序目录（或数据目录）下存在外置的 `photocraft/` 目录，同名文件优先用外置版本，便于自行更新 PhotoCraft；
- 修改 `crates/rainy-app/photocraft/` 里的文件增删时，要同步 `crates/rainy-app/src/lib.rs` 中的 `PHOTOCRAFT_EMBED` 表并重新编译。

### 安装程序

安装程序由 NSIS 3.10 从 [`installer/Rainy.nsi`](installer/Rainy.nsi) 编译（简体中文界面、LZMA 压缩、按用户安装）。
重新编译步骤：

1. 先执行 `cargo build --release -p rainy-app`，把 `target/release/rainy-app.exe` 复制到 `installer/` 目录；
2. 在 `installer/` 目录用 NSIS 编译（脚本内通过 `${__FILEDIR__}` 找仓库文件，从其它目录调用时请传脚本的绝对路径）：

```bat
makensis.exe /INPUTCHARSET UTF8 /DAPP_EXE=rainy-app.exe /DOUTFILE=Rainy-Setup-0.1.0.exe E:\path\to\Rainy\rust\installer\Rainy.nsi
```

3. 编译完成后删除 `installer/` 里的临时 `rainy-app.exe`，把产物 `Rainy-Setup-0.1.0.exe` 上传到 GitHub Releases（安装程序不打进 git 仓库）。

静默安装 / 卸载参数：`Rainy-Setup-0.1.0.exe /S /D=<安装目录>`（`/D=` 必须放最后且不加引号），
`<安装目录>\Uninstall.exe /S`。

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
    photocraft/       内置的 PhotoCraft Web 资源（14 个文件，编译时内嵌进 exe）
  rainy-spike/        命令行调试工具
installer/            安装程序脚本（Rainy.nsi）；编译出的安装程序发布在 Releases
tools/                清单生成脚本（sync_game_data.py / sync_decals.py / sync_avatars.py）
```

## 开源协议

本项目以 **GNU General Public License v3.0** 开源，全文见 [LICENSE](LICENSE)。

第三方组件遵循其各自许可：three.js、three-mesh-bvh（MIT）、Tauri 及其依赖（见 `Cargo.lock`）。
PhotoCraft 版权归 ArtCraft 团队所有（MIT OR Apache-2.0）。

特别鸣谢：**ArtCraft 团队**。
