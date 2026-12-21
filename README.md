# cosmic-meta-osd-daemon

[中文说明](README.zh-CN.md) | English

Backend daemon for [`cosmic-meta-osd`](https://github.com/aoterman12365/cosmic-meta-osd). It owns compositor/input state collection and icon resolution, and publishes a small read-only text protocol in `$XDG_RUNTIME_DIR/cosmic-meta-osd/`.

The frontend only reads the generated files. Any panel/applet/script can also consume the same state files.

## Features

- Multi-compositor provider plugins (shared objects, loaded with `dlopen`):
  - `provider-cosmic.so` — COSMIC `ext-workspace-v1` + `ext-foreign-toplevel-list-v1` + `cosmic-toplevel-info-unstable-v1`, streamed on a background Wayland connection
  - `provider-niri.so` — `niri msg --json workspaces/windows` (discovers `NIRI_SOCKET` from `$XDG_RUNTIME_DIR/niri.*.sock`)
  - `provider-sway.so` — `swaymsg -t get_workspaces/get_tree`; also supports scroll (`scroll-ipc.*.sock`, `scrollmsg`)
  - `provider-hyprland.so` — `hyprctl -j workspaces/activeworkspace/clients`
  - `provider-mango.so` — `mmsg get all-tags/all-monitors/all-clients`
- Automatic provider detection from `XDG_CURRENT_DESKTOP`, environment variables and runtime sockets
- evdev Meta press/release monitoring (works with kanata/other remappers' virtual keyboard output)
- Desktop entry + icon theme resolution with configurable generated icon size and theme
- Pre-renders icons to PNG once (44/64/... px configurable) and caches them in the runtime directory
- Atomic state file updates via `write(tmp) + rename()`; inotify-friendly
- Heartbeat timestamp while Meta is held so the frontend can hide stale state if the daemon dies
- Runtime hot reload of `backend.json` (~1 s)

## Requirements

- Nix with flakes enabled for the packaged build (manual compilation is also possible)
- Wayland session; for COSMIC/niri/sway/scroll/Hyprland/mango the matching CLI tool must be in `PATH`
- User needs read access to `/dev/input/event*` (typically `input` group) for Meta monitoring

## Usage with Nix flakes

```bash
# Build
nix build github:aoterman12365/cosmic-meta-osd-daemon

# Run from the flake
nix run github:aoterman12365/cosmic-meta-osd-daemon

# Or add as a flake input
inputs.cosmic-meta-osd-daemon.url = "github:aoterman12365/cosmic-meta-osd-daemon";
# then use inputs.cosmic-meta-osd-daemon.packages.${pkgs.system}.default
```

The package installs `bin/cosmic-meta-osd-daemon` and `lib/cosmic-meta-osd/provider-*.so`.

## Configuration

Config path: `~/.config/cosmic-meta-osd/backend.json`  
Override: `COSMIC_META_OSD_BACKEND_CONFIG=/path/to/backend.json`

An example is in [`examples/backend.json`](examples/backend.json).

| Key | Default | Description |
| --- | --- | --- |
| `icon_px` | `64` | Pixel size of pre-rendered icon PNGs (clamped 16–512) |
| `icon_theme` | `""` | Icon theme override; empty means follow GTK icon theme settings |
| `fallback_themes` | `["hicolor","Adwaita","Cosmic","Papirus","breeze","breeze-dark"]` | Fallback theme search order |

Changing `icon_px` or `icon_theme` re-renders cached PNGs, updates `icons.json`, and the frontend reloads them automatically.

## Runtime output

Default runtime directory: `$XDG_RUNTIME_DIR/cosmic-meta-osd`  
Override for testing: `COSMIC_META_OSD_RUNTIME_DIR=/tmp/...`

Directory is created with mode `0700`; JSON/PNG files with mode `0600`.

Files:

- `state.json` — current workspace/window state + `meta_held` + `updated_ms`
- `icons.json` — `app_id -> absolute PNG path` table + icon metadata
- `icons/icon-<hash>.png` — pre-rendered RGBA icons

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
  ]
}
```

`updated_ms` uses `CLOCK_MONOTONIC` milliseconds. While `meta_held` is true the daemon refreshes `updated_ms` every second as a heartbeat.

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

## systemd user service

An example unit is in [`examples/cosmic-meta-osd-daemon.service`](examples/cosmic-meta-osd-daemon.service). Start it on `graphical-session.target` with `ConditionEnvironment=WAYLAND_DISPLAY`.

The frontend (`cosmic-meta-osd`) is a separate repository:
https://github.com/aoterman12365/cosmic-meta-osd

## Debugging

```bash
# Print normalized workspace/window state for the current compositor
cosmic-meta-osd-daemon --dump

# Force a provider
cosmic-meta-osd-daemon --provider niri --dump
cosmic-meta-osd-daemon --provider cosmic --dump

# Verbose daemon logs
cosmic-meta-osd-daemon -v
```

`COSMIC_META_OSD_PROVIDER` can also force a provider at runtime.

## License

MIT — see [LICENSE](LICENSE).
