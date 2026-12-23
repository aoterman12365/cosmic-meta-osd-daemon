use meta_shell_workspaces_core::providers::{PResult, Provider};
use meta_shell_common::json_util::{j_bool, j_i64, j_str};
use meta_shell_common::state::{Snapshot, WindowInfo, WorkspaceInfo};
use serde_json::Value;
use std::process::Command;

pub struct HyprlandProvider;

fn run_json(arg: &str) -> PResult<Value> {
    let out = Command::new("hyprctl")
        .args(["-j", arg])
        .output()
        .map_err(|e| format!("hyprctl {arg}: {e}"))?;
    if !out.status.success() {
        return Err(format!("hyprctl {arg} failed"));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("hyprctl json: {e}"))
}

impl Provider for HyprlandProvider {
    fn name(&self) -> &'static str {
        "hyprland"
    }

    fn activate_workspace(&mut self, id: i64, name: &str) -> PResult<()> {
        let target = if !name.is_empty() { name.to_string() } else { id.to_string() };
        let out = Command::new("hyprctl")
            .args(["dispatch", "workspace", &target])
            .output()
            .map_err(|e| format!("hyprctl dispatch workspace {target}: {e}"))?;
        if !out.status.success() {
            return Err(format!("hyprctl dispatch workspace {target} failed"));
        }
        Ok(())
    }

    fn focus_window(&mut self, id: &str) -> PResult<()> {
        let target = format!("address:{id}");
        let out = Command::new("hyprctl")
            .args(["dispatch", "focuswindow", &target])
            .output()
            .map_err(|e| format!("hyprctl dispatch focuswindow {target}: {e}"))?;
        if !out.status.success() {
            return Err(format!("hyprctl dispatch focuswindow {target} failed"));
        }
        Ok(())
    }

    fn fetch(&mut self) -> PResult<Snapshot> {
        let ws_root = run_json("workspaces")?;
        let active = run_json("activeworkspace").ok();
        let clients = run_json("clients").ok();
        let active_id = active.as_ref().map(|a| j_i64(a, "id", -1)).unwrap_or(-1);
        let mut snap = Snapshot::default();
        if let Some(arr) = ws_root.as_array() {
            for (i, o) in arr.iter().enumerate() {
                let id = j_i64(o, "id", i as i64 + 1);
                if id < 0 {
                    continue;
                }
                let name = j_str(o, "name")
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                snap.workspaces.push(WorkspaceInfo {
                    id,
                    index: 0,
                    name,
                    active: if active_id >= 0 { id == active_id } else { i == 0 },
                    urgent: false,
                    hidden: false,
                    windows: Vec::new(),
                });
            }
        }
        snap.workspaces.sort_by_key(|w| w.id);
        for (i, ws) in snap.workspaces.iter_mut().enumerate() {
            ws.index = i as i64 + 1;
        }
        if let Some(clients) = clients {
            if let Some(arr) = clients.as_array() {
                for o in arr {
                    let ws_obj = o.get("workspace");
                    let wid = ws_obj.map(|w| j_i64(w, "id", -1)).unwrap_or(-1);
                    let wname = ws_obj.and_then(|w| j_str(w, "name")).unwrap_or("");
                    let class = j_str(o, "class")
                        .or_else(|| j_str(o, "initialClass"))
                        .unwrap_or("unknown")
                        .to_string();
                    let title = j_str(o, "title").unwrap_or("").to_string();
                    let address = j_str(o, "address").unwrap_or("").to_string();
                    let focused = j_i64(o, "focusHistoryID", -1) == 0;
                    let win = WindowInfo {
                        id: address,
                        app_id: class,
                        title,
                        minimized: j_bool(o, "hidden", false),
                        maximized: false,
                        activated: focused,
                        sticky: j_bool(o, "pinned", false),
                    };
                    if wid < 0 || wname.starts_with("special:") {
                        snap.scratchpad.push(win);
                        continue;
                    }
                    if let Some(ws) = snap.workspaces.iter_mut().find(|w| w.id == wid) {
                        ws.windows.push(win);
                    }
                }
            }
        }
        Ok(snap)
    }
}
