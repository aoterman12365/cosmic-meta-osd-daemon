use meta_shell_workspaces_core::providers::{ensure_socket_env, PResult, Provider};
use meta_shell_common::json_util::{j_arr, j_bool, j_i64, j_str};
use meta_shell_common::state::{Snapshot, WindowInfo, WorkspaceInfo};
use std::process::Command;

pub struct NiriProvider;

impl Provider for NiriProvider {
    fn name(&self) -> &'static str {
        "niri"
    }

    fn activate_workspace(&mut self, id: i64, name: &str) -> PResult<()> {
        ensure_socket_env("niri.", ".sock", "NIRI_SOCKET");
        let target = if !name.is_empty() { name.to_string() } else { id.to_string() };
        let out = Command::new("niri")
            .args(["msg", "action", "focus-workspace", &target])
            .output()
            .map_err(|e| format!("niri focus-workspace {target}: {e}"))?;
        if !out.status.success() {
            return Err(format!("niri focus-workspace {target} failed"));
        }
        Ok(())
    }

    fn focus_window(&mut self, id: &str) -> PResult<()> {
        ensure_socket_env("niri.", ".sock", "NIRI_SOCKET");
        let out = Command::new("niri")
            .args(["msg", "action", "focus-window", "--id", id])
            .output()
            .map_err(|e| format!("niri focus-window --id {id}: {e}"))?;
        if !out.status.success() {
            return Err(format!("niri focus-window --id {id} failed"));
        }
        Ok(())
    }

    fn fetch(&mut self) -> PResult<Snapshot> {
        ensure_socket_env("niri.", ".sock", "NIRI_SOCKET");
        let ws_out = Command::new("niri")
            .args(["msg", "--json", "workspaces"])
            .output()
            .map_err(|e| format!("niri workspaces: {e}"))?;
        if !ws_out.status.success() {
            return Err("niri workspaces failed".into());
        }
        let win_out = Command::new("niri")
            .args(["msg", "--json", "windows"])
            .output()
            .map_err(|e| format!("niri windows: {e}"))?;
        let ws_json: serde_json::Value =
            serde_json::from_slice(&ws_out.stdout).map_err(|e| format!("niri ws json: {e}"))?;
        let win_json: serde_json::Value = if win_out.status.success() {
            serde_json::from_slice(&win_out.stdout).unwrap_or(serde_json::Value::Null)
        } else {
            serde_json::Value::Null
        };
        let mut snap = Snapshot::default();
        if let Some(arr) = ws_json.as_array() {
            for (i, o) in arr.iter().enumerate() {
                let id = j_i64(o, "id", (i + 1) as i64);
                let idx = j_i64(o, "idx", i as i64 + 1);
                let name = j_str(o, "name").map(|s| s.to_string()).unwrap_or_default();
                snap.workspaces.push(WorkspaceInfo {
                    id,
                    index: idx,
                    name,
                    active: j_bool(o, "is_active", false) || j_bool(o, "is_focused", false),
                    urgent: j_bool(o, "is_urgent", false),
                    hidden: false,
                    windows: Vec::new(),
                });
            }
            // niri msg --json workspaces is not guaranteed to be ordered by idx.
            snap.workspaces
                .sort_by(|a, b| a.index.cmp(&b.index).then_with(|| a.id.cmp(&b.id)));
        }
        if let Some(arr) = win_json.as_array() {
            for o in arr {
                let wid = j_i64(o, "workspace_id", -1);
                if wid < 0 {
                    continue;
                }
                let app_id = j_str(o, "app_id").unwrap_or("unknown").to_string();
                let title = j_str(o, "title").unwrap_or("").to_string();
                let wid_str = j_i64(o, "id", 0).to_string();
                let win = WindowInfo {
                    id: if wid_str == "0" { String::new() } else { wid_str },
                    app_id,
                    title,
                    minimized: j_bool(o, "is_minimized", false),
                    maximized: false,
                    activated: j_bool(o, "is_focused", false),
                    sticky: false,
                };
                if let Some(ws) = snap.workspaces.iter_mut().find(|w| w.id == wid) {
                    ws.windows.push(win);
                }
            }
        }
        Ok(snap)
    }
}

#[allow(dead_code)]
fn _unused(v: &serde_json::Value) {
    let _ = j_arr(v, "x");
}
