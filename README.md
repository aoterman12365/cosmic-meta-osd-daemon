# meta-shell-daemon

**The cross-compositor state, icon and system-metrics engine behind meta-shell.**

[中文](README.zh-CN.md) | English

![Rust](https://img.shields.io/badge/Rust-2021-orange?logo=rust&logoColor=white)
![Wayland](https://img.shields.io/badge/Wayland-COSMIC%20%7C%20niri%20%7C%20sway%20%7C%20Hyprland-2ea44f)
![Nix Flake](https://img.shields.io/badge/Nix-flake-5277C3?logo=nixos&logoColor=white)
![License](https://img.shields.io/badge/license-MIT-blue)

<p align="center">
  <img src="docs/screenshot.png" alt="Frontend UI powered by meta-shell-daemon" width="880" />
</p>

> A small set of independent Rust services with atomic runtime files and zero `.so` plugins: `workspaces`, `system`, `tray`, `bar` and `topbars`.

Rust backend services for [`meta-shell`](https://github.com/aoterman12365/meta-shell). The old monolith is split by responsibility: `meta-shell-workspaces` (providers, evdev Meta, workspace/icon state), `meta-shell-system` (system metrics), `meta-shell-tray` (SNI), `meta-shell-bar` (declarative center-island UI generation), `meta-shell-topbars` (top progress bars), `meta-shell-media` (MPRIS metadata and cover art paths) and `meta-shell-osd` (declarative OSD UI generation). Each service owns its own runtime files under `$XDG_RUNTIME_DIR/meta-shell/`.

The frontend only reads the generated files; other panels, applets or scripts can reuse the same state files.

## ✨ Highlights

- 🧠 **Built-in Rust providers** (no more `.so` plugins):
  - `cosmic` — `wayland-client` + locally generated bindings from bundled protocol XML; streams `ext-workspace-v1` + `ext-foreign-toplevel-list-v1` + `cosmic-toplevel-info-unstable-v1` events on a background Wayland connection
  - `niri` — `niri msg --json workspaces/windows` (auto-discovers `$XDG_RUNTIME_DIR/niri.*.sock`)
  - `sway` — `swaymsg -t get_workspaces/get_tree`, also supports scroll (`scroll-ipc.*.sock`, `scrollmsg`); sets `fullscreen=true` when the focused workspace contains a fullscreen container
  - `hyprland` — `hyprctl -j workspaces/activeworkspace/clients`; `special:*` windows go into `scratchpad`
  - `mango` — `mmsg get all-tags/all-monitors/all-clients`; scratchpad windows go into `scratchpad`
- 🗂 **Unified scratchpad output**: emitted as a regular workspace entry appended to `state.json.workspaces`, with its workspace name configured by `scratchpad_name` in `backend.json` (default `scratch`, e.g. `暂存`):
  - sway/scroll: `__i3_scratch` workspace
  - Hyprland: `special:*` workspaces
  - mango: `is_scratchpad` / `is_namedscratchpad`
  - COSMIC / niri: protocol has no generic scratchpad concept, so the array stays empty
- 🔎 Automatic provider selection from `XDG_CURRENT_DESKTOP`, environment variables and runtime sockets
- ⌨️ **evdev Meta monitoring**: tracks press/release, including virtual keyboards from remappers such as kanata
- 🖼 **Icon resolution & cache**: `.desktop` and icon-theme lookup with configurable size and theme
  - Pure Rust decoding/rendering with `resvg` + `tiny-skia` + `image` (SVG/PNG/JPEG); each icon is pre-rendered once to PNG and cached
- ⚡ **Atomic updates** via `write(tmp) + rename()` for inotify consumers
- 🔒 Directory permissions `0700`, file permissions `0600`
- 💓 **Heartbeat & stale protection**: refreshes timestamps while Meta is held so the frontend hides stale OSDs
- 📊 **System metrics sampling**: the dedicated `meta-shell-system` service samples battery, temperature, CPU, memory, network status/rate and volume into `system.json` on its own poll interval
- 🖥 **Fullscreen state**: `state.json` exposes a `fullscreen` boolean (supported by the sway provider) for the frontend's optional `hide_on_fullscreen` bar setting; the bar stays visible by default
- 🎛 **Config hot reload**: `backend.json` reloads within about a second

## 📦 Dependencies

- Nix with flakes for packaging (or plain `cargo build`)
- Wayland session; for niri/sway/scroll/Hyprland/mango the corresponding CLI tool must be on `PATH`
- Reading `/dev/input/event*` requires permission (usually membership in the `input` group)
- COSMIC provider requires `ext-workspace-v1`, `ext-foreign-toplevel-list-v1` and `zcosmic_toplevel_info_v1` from the compositor

## 🚀 Quick Start (Nix Flake)

```bash
# build
nix build github:aoterman12365/meta-shell-daemon

# run directly from the flake
nix run github:aoterman12365/meta-shell-daemon

# or use it as a flake input
inputs.meta-shell-daemon.url = "github:aoterman12365/meta-shell-daemon";
# inputs.meta-shell-daemon.packages.${pkgs.system}.default
```

The package installs seven binaries: `meta-shell-workspaces`, `meta-shell-system`, `meta-shell-tray`, `meta-shell-bar`, `meta-shell-topbars`, `meta-shell-media` and `meta-shell-osd`. `meta-shell-workspaces` keeps the compositor providers, evdev Meta monitoring and icon cache; the other services only consume/write their own runtime files.

Development:

```bash
nix develop
cargo build
cargo test
```

## ⚙️ Configuration

Config path: `~/.config/meta-shell/backend.json`  
Override with `META_SHELL_BACKEND_CONFIG=/path/to/backend.json`.

See [`examples/backend.json`](examples/backend.json).

| Field | Default | Description |
| --- | --- | --- |
| `icon_px` | `64` | Pre-rendered icon PNG size in pixels (clamped 16–512) |
| `icon_theme` | `""` | Icon theme override; empty follows `GTK_ICON_THEME` / GTK settings |
| `fallback_themes` | `["hicolor","Adwaita","Cosmic","Papirus","breeze","breeze-dark"]` | Fallback icon theme search order |
| `scratchpad_name` | `scratch` | Workspace name used when emitting scratchpad windows as a workspace entry (max 64 chars); no workspace is emitted when scratchpad is empty |
| `system_poll_ms` | `2000` | System metrics sampling / `system.json` write interval in milliseconds (clamped 500–60000) |
| `workspace_slots` | `[]` | Static workspace slot list (strings or numbers), e.g. `["1","2","3","4","5","6","7","8"]`. Only applied for static-workspace providers (sway/scroll); dynamic providers (niri, Hyprland, mango) use their reported workspaces as-is without synthesized empty slots |
| `workspace_count` | `0` | Shorthand when `workspace_slots` is empty: generate slots `1..N` (0 disables, max 64) |

Changing `icon_px`, `icon_theme` or `fallback_themes` clears old cache files, re-renders PNGs and updates `icons.json`; changing `scratchpad_name` rewrites `state.json` immediately. The frontend reloads either automatically.

## 📡 Runtime Output

Default runtime directory: `$XDG_RUNTIME_DIR/meta-shell`  
Override for testing with `META_SHELL_RUNTIME_DIR=/tmp/...`.

Directory permissions `0700`, JSON/PNG files `0600`.

Files:

- `state.json` — workspaces/windows (scratchpad is an extra workspace inside `workspaces`) + `meta_held` + `fullscreen` + `updated_ms`
- `icons.json` — `app_id -> absolute PNG path` map plus icon metadata
- `icons/icon-<hash>.png` — pre-rendered RGBA icons (hash includes `app_id|icon_path|icon_px` so theme/size changes never collide with stale cache)
- `system.json` — system metrics: battery percent, temperature (°C), CPU percent, memory percent, network status/rate, volume
- `tray.json` / `tray/icon-*.png` — StatusNotifierItem tray items and PNG icons (SNI watcher/host runs in a background thread)
- `tray.json` + `tray/icon-*.png` — StatusNotifierItem tray items and rendered icons for the frontend tray widget
- `bar-items.json` — complete generated bar items (`id`, `text`, font, color, slots, island/order, `beat`) owned by the backend; the frontend only reads and renders it. Content layout and alert thresholds live under `bar_content` in `backend.json`
- `control.sock` — frontend action channel: accepts `activate_workspace` / `focus_window` / `refresh` / `set_interests` / `trigger_alert` requests

`state.json`:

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

In `workspaces[]`, `index` is a provider-independent 1-based workspace ordinal, `name` is the raw workspace name reported by the compositor (may be empty), and `id` is the provider-specific identifier used to activate the workspace. With `workspace_slots` / `workspace_count`, missing static slots are synthesized as empty workspaces; clicking them sends `activate_workspace` so the provider creates/switches to the workspace. `updated_ms` uses `CLOCK_MONOTONIC` milliseconds. While `meta_held` is true the daemon refreshes `updated_ms` once per second as a heartbeat. Scratchpad windows are appended as a normal workspace entry in `workspaces` (only when non-empty); the frontend renders them with the exact same workspace pill code and has no special scratchpad handling.

`icons.json`:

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

`system.json`:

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

- Battery: `/sys/class/power_supply/BAT*`
- Temperature: prefers CPU thermal zones such as `x86_pkg_temp` / `TCPU`, falls back to `coretemp` / `k10temp` hwmon sensors
- CPU: delta from `/proc/stat`
- Memory: `MemTotal` and `MemAvailable` from `/proc/meminfo`
- Network: default-route interface from `/proc/net/route`, kind/state from `/sys/class/net`, rates from `/proc/net/dev`
- Volume: prefers `wpctl get-volume @DEFAULT_AUDIO_SINK@`, falls back to `pactl`; not executed unless `volume` is requested
- Missing hardware sets the corresponding `available` to `false`; `system_poll_ms` controls the refresh interval and `updated_ms` also uses `CLOCK_MONOTONIC` milliseconds.
- `bar-items.json` is regenerated in the daemon loop (every second for the clock, after each system sample, and on workspace/config/trigger changes) and written atomically only when content changes. Alert state such as temperature `high` / `hysteresis` / `samples` / `cooldown_ms` and the monotonic `beat` counters live in backend memory, so a frontend restart does not lose them.
- The frontend declares interests with `{"action":"set_interests","metrics":["battery","temperature","cpu","memory","network","volume"]}`; an empty set stops system sampling/writes to keep unused widgets at zero cost. `--dump-system` bypasses interest filtering and prints every field.

### `control.sock`

A `0600` Unix domain socket accepting newline-delimited JSON actions from the frontend; the daemon dispatches them through the active provider:

```json
{"action":"activate_workspace","id":2,"name":"2"}
{"action":"focus_window","id":"window-identifier"}
{"action":"refresh"}
{"action":"set_interests","metrics":["cpu","memory","network","volume"]}
{"action":"trigger_alert","widget":"cpu"}
```

Provider mappings:
- `activate_workspace`: COSMIC uses `ext-workspace-v1` `activate` + `commit`; niri uses `niri msg action focus-workspace`; sway/scroll use `swaymsg/scrollmsg workspace`; Hyprland uses `hyprctl dispatch workspace`; mango uses `mmsg dispatch view,<mask>`
- `focus_window`: COSMIC uses `cosmic-toplevel-management-unstable-v1` `activate(toplevel, seat)`; niri uses `niri msg action focus-window --id`; sway/scroll use `[con_id=<id>] focus`; Hyprland uses `hyprctl dispatch focuswindow address:<addr>`; mango uses `mmsg dispatch focusid client,<id>`

The frontend contains no compositor-specific code.

## 🛠 systemd User Service

See [`examples/meta-shell-daemon.service`](examples/meta-shell-daemon.service). Start it on `graphical-session.target` with `ConditionEnvironment=WAYLAND_DISPLAY`.

The frontend `meta-shell` is a separate repository:
https://github.com/aoterman12365/meta-shell

## 🔍 Debugging

```bash
# dump normalized workspace/window state (the scratchpad workspace is included in workspaces)
meta-shell-daemon --dump

# dump one system-metrics snapshot
meta-shell-daemon --dump-system

# force a provider
meta-shell-daemon --provider niri --dump
meta-shell-daemon --provider cosmic --dump

# verbose logs
meta-shell-daemon -v
```

At runtime `META_SHELL_PROVIDER` can also force a provider.

## 📄 License

MIT — see [LICENSE](LICENSE).

---

> 🤖 The code in this project was generated by AI.
