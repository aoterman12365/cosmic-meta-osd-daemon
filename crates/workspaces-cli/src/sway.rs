use meta_shell_workspaces_core::providers::{command_exists, ensure_socket_env, desktop_lower, PResult, Provider, WorkspaceModel};
use meta_shell_common::json_util::{j_bool, j_i64, j_str};
use meta_shell_common::state::{Snapshot, WindowInfo, WorkspaceInfo};
use serde_json::Value;
use std::process::Command;

pub struct SwayProvider;

fn cmd_name() -> &'static str {
    let d = desktop_lower();
    let scroll = d.contains("scroll") || std::env::var("SCROLLSOCK").is_ok();
    if scroll {
        ensure_socket_env("scroll-ipc.", ".sock", "SCROLLSOCK");
        if let Ok(s) = std::env::var("SCROLLSOCK") {
            if !s.is_empty() {
                std::env::set_var("SWAYSOCK", s);
            }
        }
        if command_exists("scrollmsg") {
            return "scrollmsg";
        }
    }
    ensure_socket_env("sway-ipc.", ".sock", "SWAYSOCK");
    if command_exists("swaymsg") {
        "swaymsg"
    } else {
        "scrollmsg"
    }
}

fn run_json(cmd: &str, arg: &str) -> PResult<Value> {
    let out = Command::new(cmd)
        .args(["-t", arg])
        .output()
        .map_err(|e| format!("{cmd}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{cmd} -t {arg} failed"));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("{cmd} json: {e}"))
}

fn window_from_node(node: &Value) -> Option<WindowInfo> {
    let is_win = node.get("app_id").map(|v| v.is_string()).unwrap_or(false)
        || node.get("window_properties").map(|v| v.is_object()).unwrap_or(false)
        || j_i64(node, "window", 0) > 0;
    if !is_win {
        return None;
    }
    let app_id = j_str(node, "app_id")
        .map(|s| s.to_string())
        .or_else(|| {
            node.get("window_properties")
                .and_then(|p| j_str(p, "class").or_else(|| j_str(p, "instance")))
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| "unknown".into());
    let con_id = j_i64(node, "id", 0);
    Some(WindowInfo {
        id: if con_id > 0 { con_id.to_string() } else { String::new() },
        app_id,
        title: j_str(node, "name").unwrap_or("").to_string(),
        minimized: false,
        maximized: j_i64(node, "fullscreen_mode", 0) > 0,
        activated: j_bool(node, "focused", false),
        sticky: j_bool(node, "sticky", false),
    })
}

fn collect_windows(node: &Value, out: &mut Vec<WindowInfo>) {
    if let Some(w) = window_from_node(node) {
        out.push(w);
    }
    if let Some(nodes) = node.get("nodes").and_then(|n| n.as_array()) {
        for n in nodes {
            collect_windows(n, out);
        }
    }
    if let Some(nodes) = node.get("floating_nodes").and_then(|n| n.as_array()) {
        for n in nodes {
            collect_windows(n, out);
        }
    }
}

fn traverse(node: &Value, snap: &mut Snapshot) {
    let Some(obj) = node.as_object() else { return };
    if j_str(node, "type") == Some("workspace") {
        let name = j_str(node, "name").unwrap_or("");
        if name == "__i3_scratch" {
            let mut wins = Vec::new();
            if let Some(nodes) = obj.get("nodes").and_then(|n| n.as_array()) {
                for n in nodes { collect_windows(n, &mut wins); }
            }
            if let Some(nodes) = obj.get("floating_nodes").and_then(|n| n.as_array()) {
                for n in nodes { collect_windows(n, &mut wins); }
            }
            snap.scratchpad.extend(wins);
            return;
        }
        let num = j_i64(node, "num", -1);
        if let Some(ws) = snap.workspaces.iter_mut().find(|w| w.id == num || (!name.is_empty() && w.name == name)) {
            if let Some(nodes) = obj.get("nodes").and_then(|n| n.as_array()) {
                for n in nodes { collect_windows(n, &mut ws.windows); }
            }
            if let Some(nodes) = obj.get("floating_nodes").and_then(|n| n.as_array()) {
                for n in nodes { collect_windows(n, &mut ws.windows); }
            }
        }
        return;
    }
    if let Some(nodes) = obj.get("nodes").and_then(|n| n.as_array()) {
        for n in nodes { traverse(n, snap); }
    }
    if let Some(nodes) = obj.get("floating_nodes").and_then(|n| n.as_array()) {
        for n in nodes { traverse(n, snap); }
    }
}

fn active_tree_fullscreen(tree: &Value, active_workspace: &str) -> bool {
    fn has_fullscreen_child(node: &Value) -> bool {
        if let Some(nodes) = node.get("nodes").and_then(|n| n.as_array()) {
            for n in nodes {
                if j_i64(n, "fullscreen_mode", 0) > 0 || has_fullscreen_child(n) {
                    return true;
                }
            }
        }
        if let Some(nodes) = node.get("floating_nodes").and_then(|n| n.as_array()) {
            for n in nodes {
                if j_i64(n, "fullscreen_mode", 0) > 0 || has_fullscreen_child(n) {
                    return true;
                }
            }
        }
        false
    }
    fn find_workspace<'a>(node: &'a Value, name: &str) -> Option<&'a Value> {
        if j_str(node, "type") == Some("workspace") && j_str(node, "name") == Some(name) {
            return Some(node);
        }
        for key in ["nodes", "floating_nodes"] {
            if let Some(nodes) = node.get(key).and_then(|n| n.as_array()) {
                for n in nodes {
                    if let Some(found) = find_workspace(n, name) {
                        return Some(found);
                    }
                }
            }
        }
        None
    }
    if active_workspace.is_empty() {
        return false;
    }
    find_workspace(tree, active_workspace)
        .map(has_fullscreen_child)
        .unwrap_or(false)
}

impl Provider for SwayProvider {
    fn name(&self) -> &'static str {
        "sway"
    }

    fn workspace_model(&self) -> WorkspaceModel {
        WorkspaceModel::Static
    }

    fn activate_workspace(&mut self, id: i64, name: &str) -> PResult<()> {
        let cmd = cmd_name();
        let target = if !name.is_empty() { name.to_string() } else { id.to_string() };
        let out = Command::new(cmd)
            .args(["workspace", &target])
            .output()
            .map_err(|e| format!("{cmd} workspace {target}: {e}"))?;
        if !out.status.success() {
            return Err(format!("{cmd} workspace {target} failed"));
        }
        Ok(())
    }

    fn focus_window(&mut self, id: &str) -> PResult<()> {
        let cmd = cmd_name();
        let command = format!("[con_id={id}] focus");
        let out = Command::new(cmd)
            .args(["-t", "command", &command])
            .output()
            .map_err(|e| format!("{cmd} {command}: {e}"))?;
        if !out.status.success() {
            return Err(format!("{cmd} {command} failed"));
        }
        Ok(())
    }

    fn fetch(&mut self) -> PResult<Snapshot> {
        let cmd = cmd_name();
        let ws_root = run_json(cmd, "get_workspaces")?;
        let tree = run_json(cmd, "get_tree").ok();
        let mut snap = Snapshot::default();
        let mut active_workspace = String::new();
        if let Some(arr) = ws_root.as_array() {
            for (i, o) in arr.iter().enumerate() {
                let num = j_i64(o, "num", i as i64 + 1);
                let name = j_str(o, "name").map(|s| s.to_string()).unwrap_or_default();
                if j_bool(o, "focused", false) {
                    active_workspace = name.clone();
                }
                snap.workspaces.push(WorkspaceInfo {
                    id: num,
                    index: i as i64 + 1,
                    name,
                    active: j_bool(o, "focused", false),
                    urgent: j_bool(o, "urgent", false),
                    hidden: false,
                    windows: Vec::new(),
                });
            }
        }
        if let Some(tree) = tree {
            traverse(&tree, &mut snap);
            snap.fullscreen = active_tree_fullscreen(&tree, &active_workspace);
        }
        Ok(snap)
    }
}
