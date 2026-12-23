use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowInfo {
    #[serde(default)]
    pub id: String,
    pub app_id: String,
    pub title: String,
    pub minimized: bool,
    pub maximized: bool,
    pub activated: bool,
    pub sticky: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceInfo {
    pub id: i64,
    #[serde(default)]
    pub index: i64,
    pub name: String,
    pub active: bool,
    pub urgent: bool,
    pub hidden: bool,
    pub windows: Vec<WindowInfo>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub workspaces: Vec<WorkspaceInfo>,
    #[serde(default)]
    pub scratchpad: Vec<WindowInfo>,
    #[serde(default)]
    pub fullscreen: bool,
}
