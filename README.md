# cosmic-meta-osd-daemon

[中文](README.zh-CN.md) | English

Rust backend daemon for [`cosmic-meta-osd`](https://github.com/aoterman12365/cosmic-meta-osd). It gathers compositor workspace/window/scratchpad state, listens for the evdev Meta key, resolves application icons, and publishes read-only runtime protocol files under `$XDG_RUNTIME_DIR/cosmic-meta-osd/`.

The frontend only reads the generated files; other panels, applets or scripts can reuse the same state files.

## Features

- Built-in Rust provider modules (no more `.so` plugins):
  - `cosmic` — `wayland-client` + locally generated bindings from bundled protocol XML; streams `ext-workspace-v1` + `ext-foreign-toplevel-list-v1` + `cosmic-toplevel-info-unstable-v1` events on a background Wayland connection
  - `niri` — `niri msg --json workspaces/windows` (auto-discovers `$XDG_RUNTIME_DIR/niri.*.sock`)
  - `sway` — `swaymsg -t get_workspaces/get_tree`, also supports scroll (`scroll-ipc.*.sock`, `scrollmsg`)
  - `hyprland` — `hyprctl -j workspaces/activeworkspace/clients`; `special:*` windows go into `scratchpad`
  - `mango` — `mmsg get all-tags/all-monitors/all-clients`; scratchpad windows go into `scratchpad`
- Scratchpad collection: emitted as a regular workspace entry appended to `state.json.workspaces`, with its workspace name configured by `scratchpad_name` in `backend.json` (default `scratch`, e.g. `暂存`):
  - sway/scroll: `__i3_scratch` workspace
  - Hyprland: `special:*` workspaces
  - mango: `is_scratchpad` / `is_namedscratchpad`
  - COSMIC / niri: protocol has no generic scratchpad concept, so the array stays empty
- Automatic provider selection from `XDG_CURRENT_DESKTOP`, environment variables and runtime sockets
- evdev Meta press/release monitoring (works with remappers such as kanata that emit virtual keyboard events)
- `.desktop` and icon-theme resolution; configurable icon size and theme
- Pure Rust icon decoding/rendering with `resvg` + `tiny-skia` + `image` (SVG/PNG/JPEG); each icon is pre-rendered once to PNG and cached
- Atomic updates via `write(tmp) + rename()` for inotify consumers
- Directory permissions `0700`, file permissions `0600`
- Heartbeat while Meta is held; the frontend hides stale OSD automatically if the daemon dies
- Continuously samples system metrics (battery, temperature, CPU, memory) and atomically writes `system.json` for the frontend system widget
- `backend.json` hot reloads within about a second

## Dependencies

- Nix with flakes for packaging (or plain `cargo build`)
- Wayland session; for niri/sway/scroll/Hyprland/mango the corresponding CLI tool must be on `PATH`
- Reading `/dev/input/event*` requires permission (usually membership in the `input` group)
- COSMIC provider requires `ext-workspace-v1`, `ext-foreign-toplevel-list-v1` and `zcosmic_toplevel_info_v1` from the compositor

## Nix flake

```bash
# build
nix build github:aoterman12365/cosmic-meta-osd-daemon

# run directly from the flake
nix run github:aoterman12365/cosmic-meta-osd-daemon

# or use it as a flake input
inputs.cosmic-meta-osd-daemon.url = "github:aoterman12365/cosmic-meta-osd-daemon";
# inputs.cosmic-meta-osd-daemon.packages.${pkgs.system}.default
```

The package installs only `bin/cosmic-meta-osd-daemon` (providers are compiled in).

Development:

```bash
nix develop
cargo build
cargo test
```

## Configuration

Config path: `~/.config/cosmic-meta-osd/backend.json`  
Override with `COSMIC_META_OSD_BACKEND_CONFIG=/path/to/backend.json`.

See [`examples/backend.json`](examples/backend.json).

| Field | Default | Description |
| --- | --- | --- |
| `icon_px` | `64` | Pre-rendered icon PNG size in pixels (clamped 16–512) |
| `icon_theme` | `""` | Icon theme override; empty follows `GTK_ICON_THEME` / GTK settings |
| `fallback_themes` | `["hicolor","Adwaita","Cosmic","Papirus","breeze","breeze-dark"]` | Fallback icon theme search order |
| `scratchpad_name` | `scratch` | Workspace name used when emitting scratchpad windows as a workspace entry (max 64 chars); no workspace is emitted when scratchpad is empty |
| `system_poll_ms` | `2000` | System metrics sampling / `system.json` write interval in milliseconds (clamped 500–60000) |

Changing `icon_px`, `icon_theme` or `fallback_themes` clears old cache files, re-renders PNGs and updates `icons.json`; changing `scratchpad_name` rewrites `state.json` immediately. The frontend reloads either automatically.

## Runtime output

Default runtime directory: `$XDG_RUNTIME_DIR/cosmic-meta-osd`  
Override for testing with `COSMIC_META_OSD_RUNTIME_DIR=/tmp/...`.

Directory permissions `0700`, JSON/PNG files `0600`.

Files:

- `state.json` — workspaces/windows (scratchpad is an extra workspace inside `workspaces`) + `meta_held` + `updated_ms`
- `icons.json` — `app_id -> absolute PNG path` map plus icon metadata
- `icons/icon-<hash>.png` — pre-rendered RGBA icons (hash includes `app_id|icon_path|icon_px` so theme/size changes never collide with stale cache)
- `system.json` — system metrics: battery percent, temperature (°C), CPU percent, memory percent

`state.json`:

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
    {
      "id": 3,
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

`updated_ms` uses `CLOCK_MONOTONIC` milliseconds. While `meta_held` is true the daemon refreshes `updated_ms` once per second as a heartbeat. Scratchpad windows are appended as a normal workspace entry in `workspaces` (only when non-empty); the frontend renders them with the exact same workspace pill code and has no special scratchpad handling.

`icons.json`:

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

`system.json`:

```json
{
  "version": 1,
  "updated_ms": 10979378,
  "battery": { "available": true, "percent": 78.0, "status": "Discharging" },
  "temperature": { "available": true, "celsius": 47.0 },
  "cpu": { "available": true, "percent": 12.5 },
  "memory": { "available": true, "percent": 46.2 }
}
```

- Battery: `/sys/class/power_supply/BAT*`
- Temperature: prefers CPU thermal zones such as `x86_pkg_temp` / `TCPU`, falls back to `coretemp` / `k10temp` hwmon sensors
- CPU: delta from `/proc/stat`
- Memory: `MemTotal` and `MemAvailable` from `/proc/meminfo`
- Missing hardware sets the corresponding `available` to `false`; `system_poll_ms` controls the refresh interval and `updated_ms` also uses `CLOCK_MONOTONIC` milliseconds.

## systemd user service

See [`examples/cosmic-meta-osd-daemon.service`](examples/cosmic-meta-osd-daemon.service). Start it on `graphical-session.target` with `ConditionEnvironment=WAYLAND_DISPLAY`.

The frontend `cosmic-meta-osd` is a separate repository:
https://github.com/aoterman12365/cosmic-meta-osd

## Debugging

```bash
# dump normalized workspace/window state (the scratchpad workspace is included in workspaces)
cosmic-meta-osd-daemon --dump

# dump one system-metrics snapshot
cosmic-meta-osd-daemon --dump-system

# force a provider
cosmic-meta-osd-daemon --provider niri --dump
cosmic-meta-osd-daemon --provider cosmic --dump

# verbose logs
cosmic-meta-osd-daemon -v
```

At runtime `COSMIC_META_OSD_PROVIDER` can also force a provider.

## License

MIT — see [LICENSE](LICENSE).
