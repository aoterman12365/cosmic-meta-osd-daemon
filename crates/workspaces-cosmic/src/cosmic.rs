use meta_shell_workspaces_core::providers::{PResult, Provider};
use crate::protocols::toplevel_info::v1::client::{
    zcosmic_toplevel_handle_v1, zcosmic_toplevel_info_v1,
};
use crate::protocols::toplevel_management::v1::client::zcosmic_toplevel_manager_v1;
use meta_shell_common::state::{Snapshot, WindowInfo, WorkspaceInfo};
use std::ffi::CString;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, RawFd};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{
    delegate_noop, event_created_child, Connection, Dispatch, QueueHandle,
};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
    ext_foreign_toplevel_handle_v1, ext_foreign_toplevel_list_v1,
};
use wayland_protocols::ext::workspace::v1::client::{
    ext_workspace_group_handle_v1, ext_workspace_handle_v1, ext_workspace_manager_v1,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
enum Kind {
    Normal,
    Scratchpad,
}

struct WsState {
    handle: ext_workspace_handle_v1::ExtWorkspaceHandleV1,
    name: String,
    state_bits: u32,
    coords: Vec<u32>,
    removed: bool,
}

struct TlState {
    foreign: ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1,
    cosmic: Option<zcosmic_toplevel_handle_v1::ZcosmicToplevelHandleV1>,
    identifier: String,
    app_id: String,
    title: String,
    closed: bool,
    done_count: u32,
    got_state: bool,
    maximized: bool,
    minimized: bool,
    activated: bool,
    fullscreen: bool,
    sticky: bool,
    workspaces: Vec<ext_workspace_handle_v1::ExtWorkspaceHandleV1>,
}

struct CosmicWayland {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    ws_manager: Option<ext_workspace_manager_v1::ExtWorkspaceManagerV1>,
    toplevel_list: Option<ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1>,
    toplevel_info: Option<zcosmic_toplevel_info_v1::ZcosmicToplevelInfoV1>,
    toplevel_manager: Option<zcosmic_toplevel_manager_v1::ZcosmicToplevelManagerV1>,
    seat: Option<wl_seat::WlSeat>,
    wss: Vec<WsState>,
    tls: Vec<TlState>,
    ws_done: bool,
    dirty: bool,
}

impl CosmicWayland {
    fn initial_ready(&self) -> bool {
        self.ws_done
            && self
                .tls
                .iter()
                .filter(|t| !t.closed)
                .all(|t| t.done_count >= 2 && t.got_state)
    }

    fn build_snapshot(&self) -> Snapshot {
        let mut wss: Vec<&WsState> = self.wss.iter().filter(|w| !w.removed).collect();
        wss.sort_by(|a, b| a.coords.cmp(&b.coords).then_with(|| a.name.cmp(&b.name)));
        let mut snap = Snapshot::default();
        for (idx, w) in wss.iter().enumerate() {
            let ws_active = w.state_bits & 1 != 0;
            let mut ws = WorkspaceInfo {
                id: (idx + 1) as i64,
                index: (idx + 1) as i64,
                name: w.name.clone(),
                active: ws_active,
                urgent: w.state_bits & 2 != 0,
                hidden: w.state_bits & 4 != 0,
                windows: Vec::new(),
            };
            for t in &self.tls {
                if t.closed {
                    continue;
                }
                if !t.workspaces.iter().any(|tw| tw == &w.handle) {
                    continue;
                }
                ws.windows.push(WindowInfo {
                    id: t.identifier.clone(),
                    app_id: if t.app_id.is_empty() { "unknown".into() } else { t.app_id.clone() },
                    title: t.title.clone(),
                    minimized: t.minimized,
                    maximized: t.maximized,
                    // COSMIC can keep `activated` set on a fullscreen window
                    // while its workspace is not active. Only the active
                    // workspace's active window is globally focused.
                    activated: t.activated && ws_active,
                    sticky: t.sticky,
                });
            }
            snap.workspaces.push(ws);
        }
        snap
    }
}

struct Shared {
    snapshot: Snapshot,
    ready: bool,
    version: u64,
}

enum CosmicCommand {
    ActivateWorkspace { id: i64, name: String },
    FocusWindow { id: String },
}

pub struct CosmicProvider {
    shared: Arc<(Mutex<Shared>, Condvar)>,
    wake_fd: RawFd,
    cmd_fd: RawFd,
    cmd_queue: Arc<Mutex<Vec<CosmicCommand>>>,
    started: bool,
}

impl CosmicProvider {
    pub fn new() -> Option<Self> {
        let fd = unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) };
        if fd < 0 {
            return None;
        }
        let cmd_fd = unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) };
        if cmd_fd < 0 {
            unsafe { libc::close(fd) };
            return None;
        }
        Some(Self {
            shared: Arc::new((
                Mutex::new(Shared {
                    snapshot: Snapshot::default(),
                    ready: false,
                    version: 0,
                }),
                Condvar::new(),
            )),
            wake_fd: fd,
            cmd_fd,
            cmd_queue: Arc::new(Mutex::new(Vec::new())),
            started: false,
        })
    }
}

impl Drop for CosmicProvider {
    fn drop(&mut self) {
        if self.wake_fd >= 0 {
            unsafe { libc::close(self.wake_fd) };
        }
        if self.cmd_fd >= 0 {
            unsafe { libc::close(self.cmd_fd) };
        }
    }
}

impl Provider for CosmicProvider {
    fn name(&self) -> &'static str {
        "cosmic"
    }

    fn start(&mut self) -> PResult<()> {
        if self.started {
            return Ok(());
        }
        self.started = true;
        let shared = self.shared.clone();
        let wake_fd = self.wake_fd;
        let cmd_fd = self.cmd_fd;
        let cmd_queue = self.cmd_queue.clone();
        thread::Builder::new()
            .name("cosmic-wayland".into())
            .spawn(move || {
                let _ = cosmic_thread(shared.clone(), wake_fd, cmd_fd, cmd_queue);
                let (mu, cv) = &*shared;
                let mut guard = mu.lock().unwrap();
                guard.ready = true;
                cv.notify_all();
            })
            .map_err(|e| format!("spawn cosmic thread: {e}"))?;
        Ok(())
    }

    fn fetch(&mut self) -> PResult<Snapshot> {
        let (mu, cv) = &*self.shared;
        let mut guard = mu.lock().unwrap();
        if !guard.ready {
            let (new_guard, _) = cv
                .wait_timeout(guard, Duration::from_secs(3))
                .unwrap();
            guard = new_guard;
        }
        Ok(guard.snapshot.clone())
    }

    fn activate_workspace(&mut self, id: i64, name: &str) -> PResult<()> {
        if let Ok(mut q) = self.cmd_queue.lock() {
            q.push(CosmicCommand::ActivateWorkspace {
                id,
                name: name.to_string(),
            });
        }
        signal_wake(self.cmd_fd);
        Ok(())
    }

    fn focus_window(&mut self, id: &str) -> PResult<()> {
        if let Ok(mut q) = self.cmd_queue.lock() {
            q.push(CosmicCommand::FocusWindow { id: id.to_string() });
        }
        signal_wake(self.cmd_fd);
        Ok(())
    }

    fn wake_fd(&self) -> Option<RawFd> {
        Some(self.wake_fd)
    }
}

fn signal_wake(fd: RawFd) {
    if fd >= 0 {
        let one: u64 = 1;
        unsafe {
            libc::write(fd, &one as *const u64 as *const libc::c_void, 8);
        }
    }
}

fn publish(state: &mut CosmicWayland, shared: &Arc<(Mutex<Shared>, Condvar)>, wake_fd: RawFd) {
    let snap = state.build_snapshot();
    let (mu, cv) = &**shared;
    let mut guard = mu.lock().unwrap();
    guard.snapshot = snap;
    guard.ready = true;
    guard.version = guard.version.wrapping_add(1);
    drop(guard);
    cv.notify_all();
    signal_wake(wake_fd);
}

fn memfd_file() -> std::io::Result<std::fs::File> {
    let name = CString::new("meta-shell-snap").unwrap();
    let fd = unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let file = unsafe { std::fs::File::from_raw_fd(fd) };
    file.set_len(4)?;
    Ok(file)
}

fn force_commit(
    queue: &mut wayland_client::EventQueue<CosmicWayland>,
    state: &mut CosmicWayland,
    qh: &QueueHandle<CosmicWayland>,
) -> PResult<()> {
    let Some(compositor) = state.compositor.clone() else { return Ok(()) };
    let Some(shm) = state.shm.clone() else { return Ok(()) };
    let file = memfd_file().map_err(|e| format!("memfd: {e}"))?;
    let pool = shm.create_pool(file.as_fd(), 4, qh, ());
    let buffer = pool.create_buffer(
        0,
        1,
        1,
        4,
        wl_shm::Format::Argb8888,
        qh,
        (),
    );
    let surface = compositor.create_surface(qh, ());
    surface.attach(Some(&buffer), 0, 0);
    surface.damage_buffer(0, 0, 1, 1);
    surface.commit();
    queue
        .roundtrip(state)
        .map_err(|e| format!("roundtrip: {e}"))?;
    surface.destroy();
    buffer.destroy();
    pool.destroy();
    Ok(())
}

fn drain_event_fd(fd: RawFd) {
    let mut v: u64 = 0;
    loop {
        let n = unsafe {
            libc::read(fd, &mut v as *mut u64 as *mut libc::c_void, 8)
        };
        if n != 8 {
            break;
        }
    }
}

fn cosmic_thread(
    shared: Arc<(Mutex<Shared>, Condvar)>,
    wake_fd: RawFd,
    cmd_fd: RawFd,
    cmd_queue: Arc<Mutex<Vec<CosmicCommand>>>,
) -> PResult<()> {
    let conn = Connection::connect_to_env().map_err(|e| format!("wayland connect: {e}"))?;
    let (globals, mut queue) =
        registry_queue_init::<CosmicWayland>(&conn).map_err(|e| format!("registry init: {e}"))?;
    let qh = queue.handle();

    let mut state = CosmicWayland {
        compositor: globals.bind(&qh, 1..=4, ()).ok(),
        shm: globals.bind(&qh, 1..=1, ()).ok(),
        ws_manager: globals.bind(&qh, 1..=1, ()).ok(),
        toplevel_list: globals.bind(&qh, 1..=1, ()).ok(),
        toplevel_info: globals.bind(&qh, 2..=3, ()).ok(),
        toplevel_manager: globals.bind(&qh, 1..=4, ()).ok(),
        seat: globals.bind(&qh, 1..=1, ()).ok(),
        wss: Vec::new(),
        tls: Vec::new(),
        ws_done: false,
        dirty: false,
    };
    if state.ws_manager.is_none()
        || state.toplevel_list.is_none()
        || state.toplevel_info.is_none()
    {
        return Err("COSMIC protocols unavailable".into());
    }

    for _ in 0..3 {
        queue
            .roundtrip(&mut state)
            .map_err(|e| format!("initial roundtrip: {e}"))?;
    }
    for _ in 0..150 {
        if state.initial_ready() {
            break;
        }
        force_commit(&mut queue, &mut state, &qh)?;
        queue
            .roundtrip(&mut state)
            .map_err(|e| format!("refresh roundtrip: {e}"))?;
        thread::sleep(Duration::from_millis(5));
        queue
            .roundtrip(&mut state)
            .map_err(|e| format!("refresh roundtrip 2: {e}"))?;
    }
    state.dirty = false;
    publish(&mut state, &shared, wake_fd);

    loop {
        let _ = queue.flush();
        let read_guard = queue.prepare_read();
        let wl_fd = read_guard.as_ref().map(|g| g.connection_fd().as_raw_fd());
        let mut pfds: Vec<libc::pollfd> = Vec::new();
        let wl_idx = if let Some(fd) = wl_fd {
            pfds.push(libc::pollfd { fd, events: libc::POLLIN, revents: 0 });
            Some(pfds.len() - 1)
        } else {
            None
        };
        pfds.push(libc::pollfd {
            fd: cmd_fd,
            events: libc::POLLIN,
            revents: 0,
        });
        let cmd_idx = pfds.len() - 1;
        let ret = unsafe {
            libc::poll(pfds.as_mut_ptr(), pfds.len() as libc::nfds_t, -1)
        };
        if ret < 0 {
            let err = std::io::Error::last_os_error();
            drop(read_guard);
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(format!("cosmic provider poll: {err}"));
        }
        if pfds[cmd_idx].revents & libc::POLLIN != 0 {
            drain_event_fd(cmd_fd);
            let cmds: Vec<CosmicCommand> = {
                let mut q = cmd_queue.lock().unwrap();
                std::mem::take(&mut *q)
            };
            for cmd in cmds {
                let res = match cmd {
                    CosmicCommand::ActivateWorkspace { id, name } => {
                        activate_cosmic_workspace(&mut state, id, &name)
                    }
                    CosmicCommand::FocusWindow { id } => activate_cosmic_window(&mut state, &id),
                };
                if let Err(e) = res {
                    eprintln!("cosmic provider command failed: {e}");
                }
            }
        }
        let wl_ready = wl_idx
            .map(|idx| pfds[idx].revents & libc::POLLIN != 0)
            .unwrap_or(false);
        if let Some(guard) = read_guard {
            if wl_ready {
                match guard.read() {
                    Ok(_) => {}
                    Err(wayland_client::backend::WaylandError::Io(e))
                        if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(e) => {
                        eprintln!("cosmic provider read error: {e}");
                        return Err(e.to_string());
                    }
                }
            }
        }
        if let Err(e) = queue.dispatch_pending(&mut state) {
            eprintln!("cosmic provider dispatch error: {e}");
            return Err(e.to_string());
        }
        if state.dirty {
            state.dirty = false;
            publish(&mut state, &shared, wake_fd);
        }
    }
}

fn activate_cosmic_workspace(state: &mut CosmicWayland, id: i64, name: &str) -> PResult<()> {
    let mut wss: Vec<&WsState> = state.wss.iter().filter(|w| !w.removed).collect();
    wss.sort_by(|a, b| a.coords.cmp(&b.coords).then_with(|| a.name.cmp(&b.name)));
    for (idx, w) in wss.iter().enumerate() {
        let matches_id = (idx + 1) as i64 == id;
        let matches_name = !name.is_empty() && (w.name == name || (w.name.is_empty() && (idx + 1).to_string() == name));
        if matches_id || matches_name {
            w.handle.activate();
            if let Some(manager) = &state.ws_manager {
                manager.commit();
            }
            return Ok(());
        }
    }
    Err(format!("COSMIC workspace not found: id={id} name={name}"))
}

fn activate_cosmic_window(state: &mut CosmicWayland, id: &str) -> PResult<()> {
    if id.is_empty() {
        return Err("empty window id".into());
    }
    let Some(t) = state
        .tls
        .iter()
        .find(|t| !t.closed && t.identifier == id)
    else {
        return Err(format!("COSMIC window not found: id={id}"));
    };
    let Some(handle) = &t.cosmic else {
        return Err("COSMIC toplevel handle unavailable".into());
    };
    let Some(manager) = &state.toplevel_manager else {
        return Err("COSMIC toplevel manager unavailable".into());
    };
    let Some(seat) = &state.seat else {
        return Err("wl_seat unavailable".into());
    };
    manager.activate(handle, seat);
    Ok(())
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for CosmicWayland {
    fn event(
        _state: &mut Self,
        _registry: &wl_registry::WlRegistry,
        _event: wl_registry::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(CosmicWayland: ignore wl_compositor::WlCompositor);
delegate_noop!(CosmicWayland: ignore wl_shm::WlShm);
delegate_noop!(CosmicWayland: ignore wl_shm_pool::WlShmPool);
delegate_noop!(CosmicWayland: ignore wl_buffer::WlBuffer);
delegate_noop!(CosmicWayland: ignore wl_surface::WlSurface);
delegate_noop!(CosmicWayland: ignore wl_seat::WlSeat);

impl Dispatch<zcosmic_toplevel_manager_v1::ZcosmicToplevelManagerV1, ()> for CosmicWayland {
    fn event(
        _state: &mut Self,
        _proxy: &zcosmic_toplevel_manager_v1::ZcosmicToplevelManagerV1,
        _event: zcosmic_toplevel_manager_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ext_workspace_group_handle_v1::ExtWorkspaceGroupHandleV1, ()> for CosmicWayland {
    fn event(
        _state: &mut Self,
        _proxy: &ext_workspace_group_handle_v1::ExtWorkspaceGroupHandleV1,
        _event: ext_workspace_group_handle_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ext_workspace_manager_v1::ExtWorkspaceManagerV1, ()> for CosmicWayland {
    fn event(
        state: &mut Self,
        manager: &ext_workspace_manager_v1::ExtWorkspaceManagerV1,
        event: ext_workspace_manager_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            ext_workspace_manager_v1::Event::WorkspaceGroup { .. } => {}
            ext_workspace_manager_v1::Event::Workspace { workspace } => {
                state.wss.push(WsState {
                    handle: workspace,
                    name: String::new(),
                    state_bits: 0,
                    coords: Vec::new(),
                    removed: false,
                });
                state.dirty = true;
            }
            ext_workspace_manager_v1::Event::Done => {
                state.ws_done = true;
                state.dirty = true;
                let _ = manager;
            }
            ext_workspace_manager_v1::Event::Finished => {}
            _ => {}
        }
    }

    event_created_child!(
        CosmicWayland,
        ext_workspace_manager_v1::ExtWorkspaceManagerV1,
        [
            ext_workspace_manager_v1::EVT_WORKSPACE_GROUP_OPCODE => (ext_workspace_group_handle_v1::ExtWorkspaceGroupHandleV1, ()),
            ext_workspace_manager_v1::EVT_WORKSPACE_OPCODE => (ext_workspace_handle_v1::ExtWorkspaceHandleV1, ()),
        ]
    );
}

impl Dispatch<ext_workspace_handle_v1::ExtWorkspaceHandleV1, ()> for CosmicWayland {
    fn event(
        state: &mut Self,
        proxy: &ext_workspace_handle_v1::ExtWorkspaceHandleV1,
        event: ext_workspace_handle_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let Some(w) = state.wss.iter_mut().find(|w| &w.handle == proxy) else {
            return;
        };
        match event {
            ext_workspace_handle_v1::Event::Id { .. } => {}
            ext_workspace_handle_v1::Event::Name { name } => {
                w.name = name;
                state.dirty = true;
            }
            ext_workspace_handle_v1::Event::Coordinates { coordinates } => {
                w.coords = coordinates
                    .chunks_exact(4)
                    .map(|c| u32::from_ne_bytes(c.try_into().unwrap()))
                    .collect();
                state.dirty = true;
            }
            ext_workspace_handle_v1::Event::State { state: bits } => {
                w.state_bits = bits.into();
                state.dirty = true;
            }
            ext_workspace_handle_v1::Event::Capabilities { .. } => {}
            ext_workspace_handle_v1::Event::Removed => {
                w.removed = true;
                state.dirty = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1, ()> for CosmicWayland {
    fn event(
        state: &mut Self,
        _proxy: &ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1,
        event: ext_foreign_toplevel_list_v1::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel } => {
                let cosmic = state
                    .toplevel_info
                    .as_ref()
                    .map(|info| info.get_cosmic_toplevel(&toplevel, qh, ()));
                state.tls.push(TlState {
                    foreign: toplevel,
                    cosmic,
                    identifier: String::new(),
                    app_id: String::new(),
                    title: String::new(),
                    closed: false,
                    done_count: 0,
                    got_state: false,
                    maximized: false,
                    minimized: false,
                    activated: false,
                    fullscreen: false,
                    sticky: false,
                    workspaces: Vec::new(),
                });
                state.dirty = true;
            }
            ext_foreign_toplevel_list_v1::Event::Finished => {}
            _ => {}
        }
    }

    event_created_child!(
        CosmicWayland,
        ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1,
        [
            ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1, ()),
        ]
    );
}

impl Dispatch<ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1, ()> for CosmicWayland {
    fn event(
        state: &mut Self,
        proxy: &ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let Some(t) = state.tls.iter_mut().find(|t| &t.foreign == proxy) else {
            return;
        };
        match event {
            ext_foreign_toplevel_handle_v1::Event::Closed => {
                t.closed = true;
                state.dirty = true;
            }
            ext_foreign_toplevel_handle_v1::Event::Done => {
                t.done_count += 1;
                state.dirty = true;
            }
            ext_foreign_toplevel_handle_v1::Event::Title { title } => {
                t.title = title;
                state.dirty = true;
            }
            ext_foreign_toplevel_handle_v1::Event::AppId { app_id } => {
                t.app_id = app_id;
                state.dirty = true;
            }
            ext_foreign_toplevel_handle_v1::Event::Identifier { identifier } => {
                t.identifier = identifier;
                state.dirty = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<zcosmic_toplevel_info_v1::ZcosmicToplevelInfoV1, ()> for CosmicWayland {
    fn event(
        _state: &mut Self,
        _proxy: &zcosmic_toplevel_info_v1::ZcosmicToplevelInfoV1,
        _event: zcosmic_toplevel_info_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }

    event_created_child!(
        CosmicWayland,
        zcosmic_toplevel_info_v1::ZcosmicToplevelInfoV1,
        [
            zcosmic_toplevel_info_v1::EVT_TOPLEVEL_OPCODE => (zcosmic_toplevel_handle_v1::ZcosmicToplevelHandleV1, ()),
        ]
    );
}

impl Dispatch<zcosmic_toplevel_handle_v1::ZcosmicToplevelHandleV1, ()> for CosmicWayland {
    fn event(
        state: &mut Self,
        proxy: &zcosmic_toplevel_handle_v1::ZcosmicToplevelHandleV1,
        event: zcosmic_toplevel_handle_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let Some(t) = state.tls.iter_mut().find(|t| t.cosmic.as_ref() == Some(proxy)) else {
            return;
        };
        match event {
            zcosmic_toplevel_handle_v1::Event::State { state: bytes } => {
                t.got_state = true;
                t.maximized = false;
                t.minimized = false;
                t.activated = false;
                t.fullscreen = false;
                t.sticky = false;
                for chunk in bytes.chunks_exact(4) {
                    let v = u32::from_ne_bytes(chunk.try_into().unwrap());
                    match v {
                        0 => t.maximized = true,
                        1 => t.minimized = true,
                        2 => t.activated = true,
                        3 => t.fullscreen = true,
                        4 => t.sticky = true,
                        _ => {}
                    }
                }
                state.dirty = true;
            }
            zcosmic_toplevel_handle_v1::Event::ExtWorkspaceEnter { workspace } => {
                if !t.workspaces.iter().any(|w| w == &workspace) {
                    t.workspaces.push(workspace);
                }
                state.dirty = true;
            }
            zcosmic_toplevel_handle_v1::Event::ExtWorkspaceLeave { workspace } => {
                t.workspaces.retain(|w| w != &workspace);
                state.dirty = true;
            }
            _ => {}
        }
    }
}

#[allow(dead_code)]
fn _unused(_: Kind) {}
