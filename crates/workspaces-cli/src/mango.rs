use meta_shell_workspaces_core::providers::{ensure_socket_env, PResult, Provider};
use meta_shell_common::json_util::{j_arr, j_bool, j_i64, j_str};
use meta_shell_common::state::{Snapshot, WindowInfo, WorkspaceInfo};
use serde_json::Value;
use std::process::Command;

pub struct MangoProvider;

fn run_json(args: &[&str]) -> PResult<Value> {
    let out = Command::new("mmsg")
        .args(args)
        .output()
        .map_err(|e| format!("mmsg {:?}: {e}", args))?;
    if !out.status.success() {
        return Err(format!("mmsg {:?} failed", args));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("mmsg json: {e}"))
}

fn array_has(arr: &[Value], value: i64) -> bool {
    arr.iter().any(|v| v.as_i64() == Some(value))
}

impl Provider for MangoProvider {
    fn name(&self) -> &'static str {
        "mango"
    }

    fn activate_workspace(&mut self, id: i64, name: &str) -> PResult<()> {
        ensure_socket_env("mango-", ".sock", "MANGO_INSTANCE_SIGNATURE");
        let tag = if id > 0 {
            id
        } else {
            name.parse::<i64>().unwrap_or(1)
        };
        let mask = 1i64 << ((tag - 1).clamp(0, 30) as u32);
        let arg = format!("view,{mask}");
        let out = Command::new("mmsg")
            .args(["dispatch", &arg])
            .output()
            .map_err(|e| format!("mmsg dispatch {arg}: {e}"))?;
        if !out.status.success() {
            return Err(format!("mmsg dispatch {arg} failed"));
        }
        Ok(())
    }

    fn focus_window(&mut self, id: &str) -> PResult<()> {
        ensure_socket_env("mango-", ".sock", "MANGO_INSTANCE_SIGNATURE");
        let client_arg = format!("client,{id}");
        let out = Command::new("mmsg")
            .args(["dispatch", "focusid", &client_arg])
            .output()
            .map_err(|e| format!("mmsg dispatch focusid {client_arg}: {e}"))?;
        if !out.status.success() {
            return Err(format!("mmsg dispatch focusid {client_arg} failed"));
        }
        Ok(())
    }

    fn fetch(&mut self) -> PResult<Snapshot> {
        ensure_socket_env("mango-", ".sock", "MANGO_INSTANCE_SIGNATURE");
        let tags = run_json(&["get", "all-tags"])?;
        let monitors = run_json(&["get", "all-monitors"]).ok();
        let clients = run_json(&["get", "all-clients"]).ok();
        let mut selected_monitor: Option<String> = None;
        if let Some(m) = monitors.as_ref() {
            if let Some(arr) = j_arr(m, "monitors") {
                let mut first: Option<String> = None;
                for mon in arr {
                    if let Some(name) = j_str(mon, "name") {
                        if first.is_none() {
                            first = Some(name.to_string());
                        }
                        if j_bool(mon, "active", false) {
                            selected_monitor = Some(name.to_string());
                            break;
                        }
                    }
                }
                if selected_monitor.is_none() {
                    selected_monitor = first;
                }
            }
        }
        let mut snap = Snapshot::default();
        let mut have_monitor = false;
        if let Some(all_tags) = j_arr(&tags, "all_tags") {
            for entry in all_tags {
                let mon = j_str(entry, "monitor");
                if let Some(sel) = &selected_monitor {
                    if mon.is_some() && mon != Some(sel.as_str()) {
                        continue;
                    }
                }
                if selected_monitor.is_none() && have_monitor {
                    break;
                }
                have_monitor = true;
                if let Some(list) = j_arr(entry, "tags") {
                    for (j, t) in list.iter().enumerate() {
                        let idx = j_i64(t, "index", j as i64 + 1);
                        let name = j_str(t, "name").unwrap_or("").to_string();
                        snap.workspaces.push(WorkspaceInfo {
                            id: idx,
                            index: idx,
                            name,
                            active: j_bool(t, "is_active", false),
                            urgent: j_bool(t, "is_urgent", false),
                            hidden: false,
                            windows: Vec::new(),
                        });
                    }
                }
            }
        }
        if let Some(croot) = clients.as_ref() {
            if let Some(arr) = j_arr(croot, "clients") {
                for c in arr {
                    let mon = j_str(c, "monitor");
                    if let Some(sel) = &selected_monitor {
                        if mon.is_some() && mon != Some(sel.as_str()) {
                            continue;
                        }
                    }
                    let appid = j_str(c, "appid").unwrap_or("unknown").to_string();
                    let title = j_str(c, "title").unwrap_or("").to_string();
                    let cid = j_i64(c, "id", 0).to_string();
                    let win = WindowInfo {
                        id: if cid == "0" { String::new() } else { cid },
                        app_id: appid,
                        title,
                        minimized: j_bool(c, "is_minimized", false),
                        maximized: j_bool(c, "is_maximized", false),
                        activated: j_bool(c, "is_focused", false),
                        sticky: j_bool(c, "is_global", false),
                    };
                    if j_bool(c, "is_scratchpad", false) || j_bool(c, "is_namedscratchpad", false) {
                        snap.scratchpad.push(win);
                        continue;
                    }
                    if let Some(tags) = c.get("tags").and_then(|t| t.as_array()) {
                        for ws in snap.workspaces.iter_mut() {
                            if array_has(tags, ws.id) {
                                ws.windows.push(win.clone());
                            }
                        }
                    }
                }
            }
        }
        Ok(snap)
    }
}
