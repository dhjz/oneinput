# OneInput

Windows 11 任务栏置顶贴合万能输入框（Rust + `cpui 0.4.3` + DirectComposition 透明合成）。

## 已实现（V1）

- **任务栏置顶贴合**：复用 `MyDock` 的 `DCompSurface` 方案，自动贴合 `Shell_TrayWnd` 左侧或右侧空白区，支持浅色/深色自动切换、全屏自动隐藏、Explorer 重启自恢复。
- **全局唤醒与快捷操作**：点击输入框或按 `Alt+Space` 聚焦；`↑/↓` 或 `Tab` 选择、`Enter` 执行、`Ctrl+Enter` 对文件在资源管理器中定位、`Esc` 清空/收起。
- **IP / 端口一键动作**：支持 `10.0.0.1`、`10.0.0.1:22`、`user@10.0.0.1:2222`、`host:6379`，提供 Ping、SSH、RDP、TCP 探测（输入 `ip:port` 时后台异步探测并在输入框右侧显示延迟/通断角标）。
- **内置实用输入规则**：
  - `=1+2*3`：快捷四则运算，回车复制结果。
  - `:8080`：查询端口占用进程与 PID。
  - `b <词>` / `g <词>`：Bing / Google 搜索。
  - `> <命令>`：在终端中运行命令。
  - `http://...` / `https://...`：默认浏览器打开链接。
- **参考 Arke 的自建文件索引**：后台扫描本地磁盘构建内存索引，默认排除常见开发目录（`node_modules`、`target`、`.git`、`dist`、`build`、`__pycache__`、`.venv`、`.cargo` 等）及系统目录，并支持自定义排除目录；后续 V2 可平滑切换为 NTFS MFT + USN Journal 增量索引后端。
- **自定义规则引擎**：首次运行自动生成 `config/config.toml` 与 `config/rules.toml`，右键托盘或输入框可热重载规则、切换左右停靠、重建索引。

## 运行与构建

```powershell
# 开发运行
cargo run --manifest-path d:\rust\workspace\OneInput\Cargo.toml

# 发布构建（单文件无控制台窗口）
cargo build --release --manifest-path d:\rust\workspace\OneInput\Cargo.toml
```

## 自定义规则示例（`config/rules.toml`）

```toml
[[rules]]
name = "Telnet 端口"
subtitle = "测试 {host}:{port}"
match_type = "host_port"
pattern = ""
action = "exec"
target = "powershell -NoExit -Command \"Test-NetConnection -ComputerName {host} -Port {port}\""
badge = "TCP"
enabled = true
```

支持占位符：`{input}`、`{query}`、`{host}`、`{port}`、`{user}`。
