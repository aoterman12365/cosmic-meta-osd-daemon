# meta-shell-daemon

**为 meta-shell 提供跨合成器状态、图标与系统指标的后端引擎。**

中文 | [English](README.md)

![Rust](https://img.shields.io/badge/Rust-2021-orange?logo=rust&logoColor=white)
![Wayland](https://img.shields.io/badge/Wayland-COSMIC%20%7C%20niri%20%7C%20sway%20%7C%20Hyprland-2ea44f)
![Nix Flake](https://img.shields.io/badge/Nix-flake-5277C3?logo=nixos&logoColor=white)
![License](https://img.shields.io/badge/license-MIT-blue)

<p align="center">
  <img src="docs/screenshot.png" alt="meta-shell-daemon 驱动的前端效果" width="880" />
</p>

> 一组独立的 Rust 服务，零 `.so` 插件，通过原子写入的运行时文件通信：`workspaces`、`system`、`tray`、`bar`、`topbars`。

[`meta-shell`](https://github.com/aoterman12365/meta-shell) 的后端服务，用 Rust 编写。原来的单进程大后端按职责拆分：`meta-shell-workspaces`（provider、evdev Meta、工作区/图标状态）、`meta-shell-system`（系统指标）、`meta-shell-tray`（SNI）、`meta-shell-bar`（声明式中心岛 UI 生成）、`meta-shell-topbars`（顶部进度条）、`meta-shell-media`（MPRIS 元数据与封面路径）以及 `meta-shell-osd`（声明式 OSD UI 生成）。每个服务在 `$XDG_RUNTIME_DIR/meta-shell/` 下拥有自己的运行时文件。

前端只读取生成的输出文件；其他面板、applet 或脚本也可以复用同一套状态文件。

## ✨ 功能亮点

- 🧠 **内置 Rust providers**（不再是 `.so` 插件）：
  - `cosmic` — 使用 `wayland-client` + 本地协议 XML 生成的绑定，在后台 Wayland 连接上流式接收 `ext-workspace-v1` + `ext-foreign-toplevel-list-v1` + `cosmic-toplevel-info-unstable-v1` 变化
  - `niri` — `niri msg --json workspaces/windows`（自动发现 `$XDG_RUNTIME_DIR/niri.*.sock`）
  - `sway` — `swaymsg -t get_workspaces/get_tree`，同时兼容 scroll（`scroll-ipc.*.sock`、`scrollmsg`）；当前工作区存在全屏容器时设置 `fullscreen=true`
  - `hyprland` — `hyprctl -j workspaces/activeworkspace/clients`，`special:*` 窗口归入 `scratchpad`
  - `mango` — `mmsg get all-tags/all-monitors/all-clients`，scratchpad 窗口归入 `scratchpad`
- 🗂 **暂存区统一输出**：不是单独的协议字段，而是作为一个普通工作区条目追加到 `state.json.workspaces`，工作区名称由 `backend.json` 的 `scratchpad_name` 配置（默认 `scratch`，例如可设为 `暂存`）：
  - sway/scroll：`__i3_scratch` 工作区
  - Hyprland：`special:*` 工作区
  - mango：`is_scratchpad` / `is_namedscratchpad`
  - COSMIC / niri：协议没有通用 scratchpad 概念，保持为空数组
- 🔎 根据 `XDG_CURRENT_DESKTOP`、环境变量和 runtime socket 自动选择 provider
- ⌨️ **evdev Meta 监听**：兼容 kanata 等改键工具的虚拟键盘输出
- 🖼 **图标解析与缓存**：解析 `.desktop` 与图标主题，支持配置图标尺寸/主题
  - 纯 Rust `resvg` + `tiny-skia` + `image` 解析/渲染 SVG/PNG/JPEG，每个图标只预渲染一次 PNG 并缓存
- ⚡ **原子更新**：`write(tmp) + rename()` 更新状态文件，方便 inotify 监听
- 🔒 目录权限 `0700`、文件权限 `0600`
- 💓 **心跳与过期保护**：Meta 按住期间持续刷新时间戳；守护进程异常退出后前端自动隐藏旧 OSD
- 📊 **系统指标采样**：独立的 `meta-shell-system` 服务按自己的轮询周期采样电池、温度、CPU、内存、网络状态/流量、音量并写入 `system.json`
- 🖥 **全屏状态**：`state.json` 提供 `fullscreen` 布尔值（sway 等 provider 支持），供前端可选的 `hide_on_fullscreen` 使用；默认不影响顶栏显示
- 🎛 **配置热加载**：约 1 秒内热加载 `backend.json`

## 📦 依赖

- 打包构建需要启用 flakes 的 Nix（也可以直接 `cargo build`）
- Wayland 会话；使用 niri/sway/scroll/Hyprland/mango 时，对应 CLI 工具需要在 `PATH` 中
- 监听 Meta 需要用户能读取 `/dev/input/event*`（通常在 `input` 组）
- COSMIC provider 需要合成器提供 `ext-workspace-v1`、`ext-foreign-toplevel-list-v1` 和 `zcosmic_toplevel_info_v1`

## 🚀 快速开始（Nix Flake）

```bash
# 构建
nix build github:aoterman12365/meta-shell-daemon

# 直接从 flake 运行
nix run github:aoterman12365/meta-shell-daemon

# 或作为 flake input
inputs.meta-shell-daemon.url = "github:aoterman12365/meta-shell-daemon";
# inputs.meta-shell-daemon.packages.${pkgs.system}.default
```

该包安装七个二进制：`meta-shell-workspaces`、`meta-shell-system`、`meta-shell-tray`、`meta-shell-bar`、`meta-shell-topbars`、`meta-shell-media`、`meta-shell-osd`。`meta-shell-workspaces` 保留 compositor provider、evdev Meta 监听和图标缓存；其他服务只读写自己的运行时文件。

开发：

```bash
nix develop
cargo build
cargo test
```

## ⚙️ 配置

配置路径：`~/.config/meta-shell/backend.json`  
可用 `META_SHELL_BACKEND_CONFIG=/path/to/backend.json` 覆盖。

示例见 [`examples/backend.json`](examples/backend.json)。

| 字段 | 默认值 | 说明 |
| --- | --- | --- |
| `icon_px` | `64` | 预渲染图标 PNG 的像素尺寸（限制 16–512） |
| `icon_theme` | `""` | 图标主题覆盖；留空则跟随 `GTK_ICON_THEME` / GTK 设置 |
| `fallback_themes` | `["hicolor","Adwaita","Cosmic","Papirus","breeze","breeze-dark"]` | 图标主题回退搜索顺序 |
| `scratchpad_name` | `scratch` | 暂存区窗口作为工作区条目输出时使用的工作区名称（最长 64 字符）；没有暂存窗口时不生成该工作区 |
| `system_poll_ms` | `2000` | 系统指标采样和写入 `system.json` 的间隔（毫秒，限制 500–60000） |
| `workspace_slots` | `[]` | 静态工作区槽位列表（字符串或数字），例如 `["1","2","3","4","5","6","7","8"]`。仅对静态工作区 provider（sway/scroll）生效；动态 provider（niri、Hyprland、mango）直接使用合成器返回的工作区，不再合成空槽位 |
| `workspace_count` | `0` | `workspace_slots` 为空时的简写：生成 `1..N` 个工作区槽位（0 表示关闭，最多 64） |

修改 `icon_px`、`icon_theme` 或 `fallback_themes` 后会清理旧缓存、重新渲染 PNG 并更新 `icons.json`；修改 `scratchpad_name` 会直接重写 `state.json`。前端都会自动重新加载。

## 📡 运行时输出

默认 runtime 目录：`$XDG_RUNTIME_DIR/meta-shell`  
测试时可用 `META_SHELL_RUNTIME_DIR=/tmp/...` 覆盖。

目录权限 `0700`，JSON/PNG 文件权限 `0600`。

文件：

- `state.json` — 当前工作区/窗口状态（暂存区作为额外工作区包含在 `workspaces` 中）+ `meta_held` + `fullscreen` + `updated_ms`
- `icons.json` — `app_id -> PNG 绝对路径` 映射及图标元数据
- `icons/icon-<hash>.png` — 预渲染 RGBA 图标（哈希包含 `app_id|icon_path|icon_px`，主题/尺寸变化不会与旧缓存冲突）
- `system.json` — 系统指标：电池百分比、温度（°C）、CPU 百分比、内存百分比、网络状态/流量、音量
- `tray.json` / `tray/icon-*.png` — StatusNotifierItem 托盘 item 与 PNG 图标（后台线程运行 SNI watcher/host）
- `tray.json` + `tray/icon-*.png` — StatusNotifierItem 托盘 item 与渲染后的图标，供前端 tray widget 使用
- `bar-items.json` — 后端生成的完整顶栏 item（`id`、`text`、字体、颜色、槽位、island/order、`beat`），前端只读取渲染；显示项布局与提醒阈值在后端 `backend.json` 的 `bar_content` 中配置
- `control.sock` — 前端动作通道：接收 `activate_workspace` / `focus_window` / `refresh` / `set_interests` / `trigger_alert` 请求

`state.json`：

```json
{
  "version": 1,
  "seq": 42,
  "updated_ms": 10979378,
  "compositor": "cosmic",
  "pid": 44501,
  "meta_held": true,
  "fullscreen": false,
  "workspaces": [
    {
      "id": 1,
      "index": 1,
      "name": "1",
      "active": true,
      "urgent": false,
      "hidden": false,
      "windows": [
        {
          "id": "window-identifier",
          "app_id": "foot",
          "title": "...",
          "minimized": false,
          "maximized": false,
          "activated": true,
          "sticky": false
        }
      ]
    }
    {
      "id": 3,
      "index": 3,
      "name": "scratch",
      "active": false,
      "urgent": false,
      "hidden": false,
      "windows": [
        {
          "app_id": "foot",
          "title": "scratch shell",
          "minimized": false,
          "maximized": false,
          "activated": false,
          "sticky": false
        }
      ]
    }
  ]
}
```

`workspaces[]` 中 `index` 是与 provider 无关的 1-based 工作区序号，`name` 是合成器返回的原始工作区名称（可能为空），`id` 用于后端 provider 激活工作区。配置 `workspace_slots` / `workspace_count` 后，缺失的静态槽位会以空工作区补全，点击时通过 `activate_workspace` 让 provider 创建/切换到对应工作区。`updated_ms` 使用 `CLOCK_MONOTONIC` 毫秒。`meta_held` 为 true 时守护进程每秒刷新一次 `updated_ms` 作为心跳。暂存区窗口作为一个普通工作区追加在 `workspaces` 末尾（只有存在暂存窗口时才出现），前端使用与其它工作区完全相同的 pill 代码渲染；前端不区分工作区与暂存区。

`icons.json`：

```json
{
  "version": 1,
  "icon_px": 64,
  "theme": "Papirus-Dark",
  "icons": {
    "foot": "/run/user/1000/meta-shell/icons/icon-1234abcd.png"
  }
}
```

`system.json`：

```json
{
  "version": 1,
  "updated_ms": 10979378,
  "battery": { "available": true, "percent": 78.0, "status": "Discharging" },
  "temperature": { "available": true, "celsius": 47.0 },
  "cpu": { "available": true, "percent": 12.5 },
  "memory": { "available": true, "percent": 46.2, "used_gb": 7.4, "total_gb": 16.0 },
  "network": {
    "available": true,
    "connected": true,
    "kind": "wifi",
    "interface": "wlan0",
    "rx_bps": 2048.0,
    "tx_bps": 512.0
  },
  "volume": { "available": true, "percent": 40.0, "muted": false }
}
```

- 电池：`/sys/class/power_supply/BAT*`
- 温度：优先 `x86_pkg_temp` / `TCPU` 等 CPU thermal zone，回退 `coretemp` / `k10temp` hwmon
- CPU：`/proc/stat` 差值计算
- 内存：`/proc/meminfo` 的 `MemTotal` 和 `MemAvailable`
- 网络：`/proc/net/route` 默认路由接口 + `/sys/class/net` 类型/状态 + `/proc/net/dev` 速率
- 音量：优先 `wpctl get-volume @DEFAULT_AUDIO_SINK@`，回退 `pactl`；未声明需要 `volume` 时不会执行命令
- 某项硬件不存在时对应 `available` 为 `false`；`system_poll_ms` 控制刷新频率，`updated_ms` 同样使用 `CLOCK_MONOTONIC` 毫秒。
- `bar-items.json` 在 daemon 循环中按需重新生成（时钟每秒、每次系统采样后、工作区/配置/手动触发变化后），仅在内容变化时原子写入。温度 `high` / `hysteresis` / `samples` / `cooldown_ms` 等提醒状态和单调递增的 `beat` 计数保存在后端内存中，前端重启不会丢失。
- 前端通过 `{"action":"set_interests","metrics":["battery","temperature","cpu","memory","network","volume"]}` 声明兴趣；集合为空时停止系统采样与写入，以保持未启用组件时低开销。`--dump-system` 不经过兴趣过滤，输出全部字段。

### `control.sock`

权限 `0600` 的 Unix domain socket，前端通过 JSON 行发送通用动作，后端交给当前 provider 执行：

```json
{"action":"activate_workspace","id":2,"name":"2"}
{"action":"focus_window","id":"window-identifier"}
{"action":"refresh"}
{"action":"set_interests","metrics":["cpu","memory","network","volume"]}
{"action":"trigger_alert","widget":"cpu"}
```

provider 实现：
- `activate_workspace`：COSMIC 用 `ext-workspace-v1` 的 `activate` + `commit`；niri 用 `niri msg action focus-workspace`；sway/scroll 用 `swaymsg/scrollmsg workspace`；Hyprland 用 `hyprctl dispatch workspace`；mango 用 `mmsg dispatch view,<mask>`
- `focus_window`：COSMIC 用 `cosmic-toplevel-management-unstable-v1` 的 `activate(toplevel, seat)`；niri 用 `niri msg action focus-window --id`；sway/scroll 用 `[con_id=<id>] focus`；Hyprland 用 `hyprctl dispatch focuswindow address:<addr>`；mango 用 `mmsg dispatch focusid client,<id>`

前端不包含任何合成器专属代码。

## 🛠 systemd 用户服务

示例见 [`examples/meta-shell-daemon.service`](examples/meta-shell-daemon.service)。建议在 `graphical-session.target` 上启动，并设置 `ConditionEnvironment=WAYLAND_DISPLAY`。

前端 `meta-shell` 是独立仓库：
https://github.com/aoterman12365/meta-shell

## 🔍 调试

```bash
# 输出当前合成器的规范化工作区/窗口状态（暂存区工作区也包含在 workspaces 中）
meta-shell-daemon --dump

# 输出一次当前系统指标快照
meta-shell-daemon --dump-system

# 强制指定 provider
meta-shell-daemon --provider niri --dump
meta-shell-daemon --provider cosmic --dump

# 详细日志
meta-shell-daemon -v
```

运行时也可以用 `META_SHELL_PROVIDER` 强制指定 provider。

## 📄 许可证

MIT — 见 [LICENSE](LICENSE)。

---

> 🤖 本项目的代码由 AI 生成。
