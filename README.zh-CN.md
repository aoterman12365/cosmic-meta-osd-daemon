# cosmic-meta-osd-daemon

中文 | [English](README.md)

[`cosmic-meta-osd`](https://github.com/aoterman12365/cosmic-meta-osd) 的后端守护进程。负责采集合成器与输入设备状态、解析应用图标，并在 `$XDG_RUNTIME_DIR/cosmic-meta-osd/` 下发布一组只读文本协议文件。

前端只读取生成的输出文件；其他面板、applet 或脚本也可以复用同一套状态文件。

## 功能

- 多合成器 provider 插件（`.so`，通过 `dlopen` 加载）：
  - `provider-cosmic.so` — COSMIC `ext-workspace-v1` + `ext-foreign-toplevel-list-v1` + `cosmic-toplevel-info-unstable-v1`，在后台 Wayland 连接上流式接收变化
  - `provider-niri.so` — `niri msg --json workspaces/windows`（自动发现 `$XDG_RUNTIME_DIR/niri.*.sock`）
  - `provider-sway.so` — `swaymsg -t get_workspaces/get_tree`，同时兼容 scroll（`scroll-ipc.*.sock`、`scrollmsg`）
  - `provider-hyprland.so` — `hyprctl -j workspaces/activeworkspace/clients`
  - `provider-mango.so` — `mmsg get all-tags/all-monitors/all-clients`
- 根据 `XDG_CURRENT_DESKTOP`、环境变量和 runtime socket 自动选择 provider
- 监听 evdev 的 Meta 按下/松开（兼容 kanata 等改键工具的虚拟键盘输出）
- 解析 `.desktop` 与图标主题；支持配置生成的图标尺寸和图标主题
- 每个图标只预渲染一次 PNG 并缓存到 runtime 目录
- 通过 `write(tmp) + rename()` 原子更新状态文件，方便 inotify 监听
- Meta 按住期间持续刷新心跳时间戳；守护进程异常退出后前端可自动隐藏旧 OSD
- 约 1 秒内热加载 `backend.json`

## 依赖

- 打包构建需要启用 flakes 的 Nix（也可以手动编译）
- Wayland 会话；使用 COSMIC/niri/sway/scroll/Hyprland/mango 时，对应 CLI 工具需要在 `PATH` 中
- 监听 Meta 需要用户能读取 `/dev/input/event*`（通常在 `input` 组）

## 使用 Nix flake

```bash
# 构建
nix build github:aoterman12365/cosmic-meta-osd-daemon

# 直接从 flake 运行
nix run github:aoterman12365/cosmic-meta-osd-daemon

# 或作为 flake input
inputs.cosmic-meta-osd-daemon.url = "github:aoterman12365/cosmic-meta-osd-daemon";
# 然后使用 inputs.cosmic-meta-osd-daemon.packages.${pkgs.system}.default
```

该包安装 `bin/cosmic-meta-osd-daemon` 和 `lib/cosmic-meta-osd/provider-*.so`。

## 配置

配置路径：`~/.config/cosmic-meta-osd/backend.json`  
可用 `COSMIC_META_OSD_BACKEND_CONFIG=/path/to/backend.json` 覆盖。

示例见 [`examples/backend.json`](examples/backend.json)。

| 字段 | 默认值 | 说明 |
| --- | --- | --- |
| `icon_px` | `64` | 预渲染图标 PNG 的像素尺寸（限制 16–512） |
| `icon_theme` | `""` | 图标主题覆盖；留空则跟随 GTK 图标主题设置 |
| `fallback_themes` | `["hicolor","Adwaita","Cosmic","Papirus","breeze","breeze-dark"]` | 图标主题回退搜索顺序 |

修改 `icon_px` 或 `icon_theme` 后会重新渲染缓存的 PNG、更新 `icons.json`，前端会自动重新加载。

## 运行时输出

默认 runtime 目录：`$XDG_RUNTIME_DIR/cosmic-meta-osd`  
测试时可用 `COSMIC_META_OSD_RUNTIME_DIR=/tmp/...` 覆盖。

目录权限 `0700`，JSON/PNG 文件权限 `0600`。

文件：

- `state.json` — 当前工作区/窗口状态 + `meta_held` + `updated_ms`
- `icons.json` — `app_id -> PNG 绝对路径` 映射及图标元数据
- `icons/icon-<hash>.png` — 预渲染 RGBA 图标

`state.json`：

```json
{
  "version": 1,
  "seq": 42,
  "updated_ms": 10979378,
  "compositor": "cosmic",
  "pid": 44501,
  "meta_held": true,
  "workspaces": [
    {
      "id": 1,
      "name": "1",
      "active": true,
      "urgent": false,
      "hidden": false,
      "windows": [
        {
          "app_id": "foot",
          "title": "...",
          "minimized": false,
          "maximized": false,
          "activated": true,
          "sticky": false
        }
      ]
    }
  ]
}
```

`updated_ms` 使用 `CLOCK_MONOTONIC` 毫秒。`meta_held` 为 true 时守护进程每秒刷新一次 `updated_ms` 作为心跳。

`icons.json`：

```json
{
  "version": 1,
  "icon_px": 64,
  "theme": "Papirus-Dark",
  "icons": {
    "foot": "/run/user/1000/cosmic-meta-osd/icons/icon-1234abcd.png"
  }
}
```

## systemd 用户服务

示例见 [`examples/cosmic-meta-osd-daemon.service`](examples/cosmic-meta-osd-daemon.service)。建议在 `graphical-session.target` 上启动，并设置 `ConditionEnvironment=WAYLAND_DISPLAY`。

前端 `cosmic-meta-osd` 是独立仓库：
https://github.com/aoterman12365/cosmic-meta-osd

## 调试

```bash
# 输出当前合成器的规范化工作区/窗口状态
cosmic-meta-osd-daemon --dump

# 强制指定 provider
cosmic-meta-osd-daemon --provider niri --dump
cosmic-meta-osd-daemon --provider cosmic --dump

# 详细日志
cosmic-meta-osd-daemon -v
```

运行时也可以用 `COSMIC_META_OSD_PROVIDER` 强制指定 provider。

## 许可证

MIT — 见 [LICENSE](LICENSE)。
