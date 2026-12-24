# OneInput · Windows 任务栏置顶万能输入框

> A lightweight, pure CPU-rendered native Windows taskbar universal input bar (Rust + CPUI 0.4.3 + DirectComposition, zero WebView2).

**OneInput** 是一款驻留在 Windows 10 / 11任务栏之上的原生万能输入框，纯 CPU 渲染（无 WebView2、无浏览器运行时，空闲修剪工作集内存），集**毫秒级本地文件检索（兼容 Arke `ARKEIDX8/9` + `ARKEDLT3` 增量）**、**二维码生成与剪贴板/拖拽识别**、**网络工具（Ping / SSH / RDP / 端口探测）**、**免 Key 并发翻译**与**网页快捷搜索**于一体。

- GitHub 仓库：<https://github.com/dhjz/oneinput>
- Releases 下载：<https://github.com/dhjz/oneinput/releases>

## 核心功能

- **任务栏置顶胶囊输入框**：
  - 自动适配 Win10 / Win11（含 125%/150% DPI 缩放与多显示器工作区钳制），支持停靠左侧 / 右侧、微调 `X / Y` 偏移与宽高。
  - 支持独立设置输入框浅色 / 深色 / 跟随系统主题（Win11 默认浅色、Win10 默认深色）、背景不透明度（默认 `0.50`，支持 `0.0–1.0`，边框最低保留可见度且文字不透明）以及自定义边框颜色（留空跟随主题，浅色默认 `#C6CAD3`）。
  - 完整原生编辑体验：鼠标点击定位、拖选、双击选词、`Ctrl+←/→` 跳词、`Shift+←/→` / `Shift+Home/End` 选区、`Ctrl+Backspace/Delete`、选区复制/剪切/粘贴。
- **毫秒级文件检索（Arke 索引 + 并行扫描）**：
  - 支持直接只读 `mmap` 复用 Arke 索引目录（默认 `~\AppData\Local\Arke`，支持 `~` 与 `%ENV%` 展开，零堆拷贝且不锁文件），自动加载伴随 `.delta` 增量文件（`ARKEDLT3`）；也可在设置页手动选盘自建 `data\index.bin`（`ARKEIDX8` + `OIMETA01` 元数据）。
  - 多盘符索引通过 `std::thread::scope` 并行扫描；失焦 30 秒后自动卸载 `mmap` 句柄并修剪内存，下次搜索时自动惰性重映射。
  - 支持 7 大分类直选（全部 / 应用 / 文档 / 图片 / 视频 / 音频 / 代码）、大小筛选（0–5M / 0–10M / >1M / >10M / >100M / >1G / 空文件）、日期筛选（今天 / 本周 / 本月 / 今年）、排序方式（修改时间倒序、大小正/倒序）。
  - 支持正则 / 通配检索：`r:`、`rg:`、`re:`、`regex:` 或 `/pattern/`（默认忽略大小写，至少 3 个有效字符后触发检索）。
  - 250ms 输入防抖、后台异步检索、异步提取系统 Shell 图标；文件行支持点击默认打开、`Ctrl+↵` 定位文件夹、快捷图标（打开文件夹 / 复制文件 / 复制路径）以及原生 Windows 右键菜单（`IContextMenu`）。
  - 文件模式下支持 `Ctrl+V` 直接粘贴剪贴板中的文件/文件夹到结果列表。
- **二维码生成与识别（纯内存不落盘）**：
  - 输入任意文本即时生成 `250×250` 紧凑二维码弹窗（支持左键/`Esc` 关闭，右键/`S` 保存）。
  - 在「二维码」模式下支持**拖入图片**或直接 **`Ctrl+V` 粘贴截图 / 微信 / 网页图片**（优先 `PNG`，兼容 `CF_DIBV5` / `CF_DIB`），使用 Windows 内置 WIC + `rqrr` 全程内存识别，识别完即销毁不落盘。
  - 识别结果默认点击整条即复制；URL 额外提供打开链接图标。
- **网络、翻译与效率工具**：
  - 输入 `ip` 或 `ip:port` 时后台异步探测 TCP 可达性并显示延迟角标，支持 SSH / RDP / 端口探测等快捷动作。
  - 支持 `tr ` / `翻译 ` 或切换翻译模式进行多平台并发翻译（免 Key + 可选火山 / 百度 / 阿里云 API Key，见下文「翻译配置」）。
  - 支持拖入普通文件计算 MD5 / SHA-256。
  - 自动模式支持自定义优先级（优先文件 / 优先网页），输入正则前缀始终走文件检索。
- **系统集成与设置**：
  - 托盘常驻（显示版本号 `v0.1.0`）、开机自启（`HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Run`）、检查更新（对接 GitHub Releases）、自定义全局唤醒快捷键（默认 `Alt+Space`）。
  - 独立设置窗口支持底部固定操作栏（保存并生效 / 打开 `data` 目录），排除目录多行输入、Arke 目录实时校验、最大结果数设置（默认 100）。

## 配置与数据

OneInput 采用便携设计，配置自动保存在程序同目录的 `data\config.json`（优先于 `config.toml`）：

- `side`：停靠侧（Win11 默认左侧，Win10 默认右侧）
- `bar_theme`：输入框主题（Win11 默认浅色，Win10 默认深色）
- `bar_opacity`：输入框背景不透明度（默认 `0.50`）
- `bar_border_color`：自定义边框颜色（如 `#C6CAD3`，留空跟随主题）
- `arke_data_dir`：Arke 数据目录（默认 `~\AppData\Local\Arke`，支持 `~` 与 `%LOCALAPPDATA%` 等环境变量）
- `default_mode`：自动模式优先策略（文件 / 网页）
- `expand_on_focus`：空输入框聚焦时是否自动展开模式选项（默认 `false`）
- `max_file_results`：文件搜索最大展示条数（默认 `100`）
- `hotkey_alt_space` / `hotkey_text`：全局唤醒快捷键开关与组合键（默认 `Alt+Space`）

## 翻译配置（可选 API Key）

切换到「翻译」模式，或在输入框输入 `tr <文本>` / `翻译 <文本>` 后**按回车**，即可并发请求多个翻译平台并流式展示结果（输入过程中不发起请求，避免消耗 API 额度）。

### 支持的翻译渠道

| 渠道 | 徽标 | 是否需要 Key | 源语种处理 | 说明 |
| :--- | :--- | :--- | :--- | :--- |
| Google | `GOOGLE` | 否 | 按中/英自动切换 | 免 Key 并发 |
| MyMemory | `MYMEM` | 否 | 按中/英自动切换 | 免 Key 并发 |
| 有道词典 | `有道` | 否 | 接口自动识别 | 免 Key 并发 |
| **火山翻译** | `火山` | 是（AK / SK） | 按中/英自动切换 | 需在 `translate.json` 或设置页填写；V4 `HMAC-SHA256` 签名 |
| **百度翻译** | `百度` | 是（APP ID / 密钥） | `from=auto` 自动识别 | 需在 `translate.json` 或设置页填写；`MD5` 签名 |
| **阿里云翻译** | `阿里` | 是（AccessKey ID / Secret） | `SourceLanguage=auto` 自动识别 | 需在 `translate.json` 或设置页填写；`ACS3-HMAC-SHA256` 签名 |

> **自动中英互译规则**：程序通过 `has_cjk` 检测输入是否包含中文汉字（`\u{4E00}–\u{9FFF}`）：含中文时目标语言设为英文（`en`），不含中文时目标语言设为中文（`zh` / `zh-CN`）。

### 独立配置文件 `data\translate.json`

翻译 API 密钥单独存放在程序同目录的 `data\translate.json`，与 `config.json` / `config.toml` 解耦，方便单独分发或替换。触发翻译时会实时读取该文件，**替换文件后无需重启即可生效**；也可在设置窗口的「翻译 API」卡片中直接填写并保存。

```json
{
  "volc_access_key": "",
  "volc_secret_key": "",
  "baidu_app_id": "",
  "baidu_secret_key": "",
  "aliyun_access_key_id": "",
  "aliyun_access_key_secret": ""
}
```

留空的平台会自动跳过，仅启用免 Key 翻译。

- 火山翻译 API 文档：<https://docs.volcengine.com/docs/machine-translation/text-translation-api?lang=zh>
- 百度翻译通用文本翻译：<https://fanyi-api.baidu.com/product/113>
- 阿里云机器翻译（`mt.aliyuncs.com` · `TranslateGeneral`）

## 自己编译

需要 Rust toolchain（详见 [Cargo.toml](Cargo.toml)，`edition = "2024"`、`rust-version = "1.89"`）。

```powershell
# Windows 本机构建脚本（交互菜单或直接传参）
.\build_input.bat      # 交互菜单
cargo check            # 编译检查
cargo test             # 运行单元测试
cargo build --release  # 生成 target\release\OneInput.exe
```

## 目录结构

```text
OneInput/
├── Cargo.toml / build.rs / build_input.bat
├── .github/workflows/release.yml   自动构建与 GitHub Release 发布工作流
└── src/
    ├── main.rs          入口与单实例/设置窗口分发
    ├── overlay.rs       主窗口与下拉弹窗消息循环、异步检索/图标/粘贴/托盘
    ├── ui.rs            CPUI 输入框与文件结果/工具栏/右键菜单绘制
    ├── theme.rs         浅色/深色任务栏调色板与 Hex 颜色解析
    ├── surface.rs       DirectComposition 离屏渲染与交换链自适应
    ├── config.rs        data/config.json 持久化与 ~/%% 路径展开
    ├── rules.rs         模式识别、正则前缀、网络与工具规则引擎
    ├── arke_index.rs    ARKEIDX8/9 只读 mmap、ARKEDLT3 增量与并行检索
    ├── arke_build.rs    本地自建 ARKEIDX8 + OIMETA01 索引器
    ├── indexer.rs       统一索引入口、30s 空闲卸载与惰性重映射
    ├── shell_icon.rs    系统 Shell 小图标异步提取与缓存
    ├── actions.rs       文件/剪贴板/CF_HDROP/原生右键菜单/自启/更新检查
    ├── tools.rs         二维码生成与 WIC + rqrr 内存识别、翻译、哈希
    ├── settings.rs      独立设置窗口（固定底部保存栏）
    └── log.rs           轻量运行日志
```

## 开源协议与致谢

本项目遵循 **MIT** 协议开源。

- [CPUI](https://github.com/DEEIX-AI/cpui)：基于 CPUI 0.4.3 纯 CPU 渲染 UI 框架构建界面。
- [qrcode](https://crates.io/crates/qrcode) & [rqrr](https://crates.io/crates/rqrr)：二维码生成与解码。
- [Arke](https://github.com/)：`ARKEIDX8/9` 与 `ARKEDLT3` 索引格式兼容参考。
