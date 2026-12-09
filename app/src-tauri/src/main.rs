// Geen extra consolevenster op Windows in release-builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! YorVM desktop-app: een dunne Tauri-schil rond yorvm-core.
//! Elke functie hieronder is een "command" die de UI (ui/app.js) aanroept.

use std::collections::HashMap;
use std::sync::{Condvar, Mutex};

use yorvm_core::launch::{self, DisplayMode, RunningVm, RuntimeInfo, StartContext};
use yorvm_core::yornet::{YorNet, YorNetKind, YorNetManager, YorNetStatus, YorNetStore};
use yorvm_core::{devices, disk, host::HostInfo, import, qemu, qmp::Qmp, store::Store, templates, unattend, vm::VmConfig};
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager, State};

struct AppState {
    host: HostInfo,
    loc: qemu::QemuLocator,
    store: Store,
    running: Mutex<HashMap<String, RunningVm>>,
    /// Draaiende YorNet-switches en -routers.
    nets: YorNetManager,
    net_store: YorNetStore,
    /// Passwords of running encrypted VMs, only in memory,
    /// so that a reboot in the VM works without asking again. Gone as soon as the VM stops.
    passwords: Mutex<HashMap<String, String>>,
    /// Download of the virtio-win CD (drivers for Windows VMs).
    guest_dl: std::sync::Arc<yorvm_core::guest::Download>,
    /// One fixed QMP connection per running VM. QEMU only accepts one client
    /// at a time and leaks a socket per closed connection on Windows (F33),
    /// so we do not open a new one per call.
    qmp_pool: Mutex<HashMap<String, QmpSlot>>,
    qmp_cv: Condvar,
    /// Local REST API (only if the user turns it on).
    api: Mutex<Option<yorvm_core::restapi::ApiServer>>,
    /// Remote access: the gateway (this computer) and open tunnels to
    /// screens of remote computers ("<remote>:<vm>" -> tunnels).
    gateway: Mutex<Option<yorvm_core::remote::Gateway>>,
    tunnels: Mutex<HashMap<String, Vec<yorvm_core::remote::Tunnel>>>,
    /// Seamless: reader per running VM (vm-id -> (port, reader)).
    seamless: Mutex<HashMap<String, (u16, yorvm_core::seamless::Watcher)>>,
    /// Set when the user confirmed that YorVM may close with running VMs.
    quitting: std::sync::atomic::AtomicBool,
    /// VMs that are starting now (not yet in `running`): count when closing.
    starting: std::sync::atomic::AtomicUsize,
    /// The user closes YorVM: do not start new VMs any more.
    closing: std::sync::atomic::AtomicBool,
}

struct QmpSlot {
    port: u16,
    conn: Option<Qmp>,
    busy: bool,
}

/// Borrowed QMP connection; goes back to the pool when released
/// (tenzij ze stuk is).
struct QmpLease<'a> {
    state: &'a AppState,
    id: String,
    port: u16,
    conn: Option<Qmp>,
}

impl std::ops::Deref for QmpLease<'_> {
    type Target = Qmp;
    fn deref(&self) -> &Qmp {
        self.conn.as_ref().unwrap()
    }
}

impl std::ops::DerefMut for QmpLease<'_> {
    fn deref_mut(&mut self) -> &mut Qmp {
        self.conn.as_mut().unwrap()
    }
}

impl Drop for QmpLease<'_> {
    fn drop(&mut self) {
        let conn = self.conn.take().filter(|c| !c.is_broken());
        if let Some(slot) = self.state.qmp_pool.lock().unwrap().get_mut(&self.id) {
            if slot.port == self.port {
                slot.busy = false;
                slot.conn = conn;
            }
        }
        self.state.qmp_cv.notify_all();
    }
}

impl AppState {
    /// Clean up VMs that have stopped (shut down from the guest, crashed, ...).
    /// If a VM stopped because it restarted, it is started again straight away
    /// as a fresh QEMU process (without ISO, so from the disk).
    /// Windows: after stopping a bridged VM clean up the network bridge,
    /// unless another bridged VM is still running. Happens in the background
    /// (the permission window must not hold up `reap`).
    fn release_bridge_if_unused(&self, id: &str) {
        use yorvm_core::{host::HostOs, vm::NetMode};
        if self.host.os != HostOs::Windows {
            return;
        }
        let Ok(vm) = self.store.get(id) else { return };
        let mut taps = Vec::new();
        let mut phys = Vec::new();
        for (i, n) in vm.nics().into_iter().enumerate() {
            if let NetMode::Bridged(value) = n {
                taps.push(yorvm_core::hostsetup::windows_tap_name(&vm.id, i));
                if !phys.contains(value) {
                    phys.push(value.clone());
                }
            }
        }
        if taps.is_empty() {
            return;
        }
        let others: Vec<String> = self.running.lock().unwrap().keys().cloned().collect();
        let still_bridged = others.iter().any(|o| {
            self.store.get(o).map(|v| v.nics().iter().any(|n| matches!(n, NetMode::Bridged(_)))).unwrap_or(false)
        });
        if still_bridged {
            return;
        }
        std::thread::spawn(move || {
            let _ = yorvm_core::hostsetup::release_windows_bridge(&taps, &phys);
        });
    }

    fn reap(&self) {
        let mut restart = Vec::new();
        let mut stopped = Vec::new();
        self.running.lock().unwrap().retain(|id, v| {
            if v.alive() {
                return true;
            }
            if v.wants_restart() {
                restart.push((id.clone(), v.mode));
            } else {
                stopped.push(id.clone());
            }
            false
        });
        for id in &stopped {
            self.forget_qmp(id);
        }
        for id in stopped {
            self.passwords.lock().unwrap().remove(&id);
            self.release_bridge_if_unused(&id);
        }
        for (id, mode) in restart {
            self.forget_qmp(&id);
            let Ok(vm) = self.store.get(&id) else { continue };
            let pw = self.passwords.lock().unwrap().get(&id).cloned();
            match self.start(&vm, false, mode, pw.as_deref()) {
                Ok(run) => {
                    self.running.lock().unwrap().insert(id, run);
                }
                Err(_) => {
                    self.passwords.lock().unwrap().remove(&id);
                }
            }
        }
    }

    fn start(&self, vm: &VmConfig, boot_iso: bool, mode: DisplayMode, password: Option<&str>) -> yorvm_core::Result<RunningVm> {
        let ctx = StartContext { password, nets: Some(&self.nets) };
        launch::start_with(&self.store, &self.loc, &self.host, vm, boot_iso, mode, ctx)
    }

    /// The channel to the agent in the VM (seamless and screen layout), started
    /// at first use; `None` without an image in the app.
    fn with_agent<T>(&self, id: &str, f: impl FnOnce(&yorvm_core::seamless::Watcher) -> T) -> Option<T> {
        let port = self.running.lock().unwrap().get(id).and_then(|r| r.info.seamless_port);
        let mut map = self.seamless.lock().unwrap();
        let running: Vec<String> = self.running.lock().unwrap().keys().cloned().collect();
        map.retain(|k, _| running.contains(k));
        let port = port?;
        if map.get(id).map(|(p, _)| *p) != Some(port) {
            let w = yorvm_core::seamless::Watcher::start(port);
            if let Ok(vm) = self.store.get(id) {
                if vm.effective_screens() > 1 {
                    w.send(&vm.layout_message());
                }
            }
            map.insert(id.to_string(), (port, w));
        }
        Some(f(&map[id].1))
    }

    /// Running plus starting VMs.
    fn vm_count(&self) -> usize {
        self.running.lock().unwrap().len() + self.starting.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn qmp(&self, id: &str) -> Result<Option<QmpLease<'_>>, String> {
        self.reap();
        self.qmp_lease(id, true)
    }

    /// Like `qmp`, but does not wait if the connection is busy (for the list poll).
    fn try_qmp(&self, id: &str) -> Option<QmpLease<'_>> {
        self.qmp_lease(id, false).ok().flatten()
    }

    fn qmp_lease(&self, id: &str, wait: bool) -> Result<Option<QmpLease<'_>>, String> {
        let Some(port) = self.running.lock().unwrap().get(id).map(|r| r.info.qmp_port) else {
            return Ok(None);
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(40);
        let mut pool = self.qmp_pool.lock().unwrap();
        let conn = loop {
            let slot = pool.entry(id.to_string()).or_insert(QmpSlot { port, conn: None, busy: false });
            if slot.port != port {
                *slot = QmpSlot { port, conn: None, busy: false };
            }
            if !slot.busy {
                slot.busy = true;
                break slot.conn.take();
            }
            if !wait {
                return Ok(None);
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return Err("QEMU is busy, try again".into());
            }
            pool = self.qmp_cv.wait_timeout(pool, left).unwrap().0;
        };
        drop(pool);
        let conn = match conn {
            Some(c) => c,
            // The list poll does not make a connection itself: it can keep hanging
            // while another client keeps QEMU busy.
            None if !wait => {
                if let Some(slot) = self.qmp_pool.lock().unwrap().get_mut(id) {
                    slot.busy = false;
                }
                self.qmp_cv.notify_all();
                return Ok(None);
            }
            None => match Qmp::connect(port) {
                Ok(c) => c,
                Err(e) => {
                    if let Some(slot) = self.qmp_pool.lock().unwrap().get_mut(id) {
                        slot.busy = false;
                    }
                    self.qmp_cv.notify_all();
                    return if wait { Err(err(e)) } else { Ok(None) };
                }
            },
        };
        Ok(Some(QmpLease { state: self, id: id.to_string(), port, conn: Some(conn) }))
    }

    /// Throw away the connection of a stopped VM.
    fn forget_qmp(&self, id: &str) {
        self.qmp_pool.lock().unwrap().remove(id);
        self.qmp_cv.notify_all();
    }
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Serialize)]
struct HostView {
    info: HostInfo,
    app_name: &'static str,
    qemu_found: bool,
    qemu_bundled: bool,
    swtpm_found: bool,
    data_dir: String,
    accel_help: &'static str,
}

#[tauri::command]
async fn host_info(app: tauri::AppHandle) -> Result<HostView, String> {
    blocking(app, move |s| {
        Ok({
    HostView {
        info: s.host.clone(),
        app_name: yorvm_core::APP_NAME,
        qemu_found: s.loc.img().is_ok(),
        qemu_bundled: s.loc.bundled.is_some(),
        swtpm_found: s.loc.tpm(s.host.arch.unwrap_or(yorvm_core::vm::Arch::X86_64)).is_some(),
        data_dir: s.store.root().display().to_string(),
        accel_help: launch::accel_help(&s.host),
    }
        })
    })
    .await
}

#[tauri::command]
fn list_templates() -> Vec<templates::Template> {
    templates::all()
}

#[derive(Serialize)]
struct VmView {
    #[serde(flatten)]
    config: VmConfig,
    running: bool,
    /// Staat stil (gepauzeerd, slaapstand, schijffout ...): knop Hervatten.
    paused: bool,
    /// Toestand volgens QEMU (running, paused, suspended, io-error ...).
    state: Option<String>,
    native: bool,
    runtime: Option<RuntimeInfo>,
    /// MAC address per network card (to link IPs in YorNet to VMs)
    mac_addresses: Vec<String>,
}

#[tauri::command]
async fn list_vms(app: tauri::AppHandle) -> Result<Vec<VmView>, String> {
    blocking(app, move |s| {
    s.reap();
    let runtimes: HashMap<String, RuntimeInfo> =
        s.running.lock().unwrap().iter().map(|(k, v)| (k.clone(), v.info.clone())).collect();
    Ok(s.store
        .list()
        .map_err(err)?
        .into_iter()
        .map(|c| {
            let rt = runtimes.get(&c.id).cloned();
            let state = rt.as_ref().and_then(|_| s.try_qmp(&c.id)).and_then(|mut q| q.status().ok());
            // Everything that is not running and can be resumed.
            let paused = state.as_deref().is_some_and(|st| matches!(st, "paused" | "suspended" | "io-error" | "watchdog" | "debug"));
            let mac_addresses = (0..c.nics().len()).map(|i| c.mac(i)).collect();
            VmView { running: rt.is_some(), paused, state, native: s.host.is_native(c.arch), runtime: rt, mac_addresses, config: c }
        })
        .collect())
    })
    .await
}

#[derive(Deserialize)]
struct CreateRequest {
    template: String,
    name: String,
    iso: Option<String>,
    cpus: Option<u32>,
    memory_mb: Option<u32>,
    disk_gb: Option<u32>,
    /// Password to encrypt the disk (empty/absent = not encrypted).
    encrypt_password: Option<String>,
    /// Automatische installatie.
    unattended: Option<unattend::UnattendedSetup>,
    network: Option<yorvm_core::vm::NetMode>,
}

#[tauri::command]
async fn create_vm(app: tauri::AppHandle, req: CreateRequest) -> Result<VmConfig, String> {
    blocking(app, move |s| {
        let t = templates::find(&req.template).ok_or("onbekend template")?;
        let mut vm = t.instantiate(&req.name);
        vm.iso = req.iso.filter(|p| !p.is_empty()).map(Into::into);
        if let Some(v) = req.cpus { vm.cpus = v; }
        if let Some(v) = req.memory_mb { vm.memory_mb = v; }
        if let Some(v) = req.disk_gb { vm.disk_gb = v; }
        if let Some(n) = req.network { vm.network = n; }
        if let Some(u) = &req.unattended {
            // Check first, so that no half VM is left behind.
            u.validate()?;
            if vm.iso.is_none() {
                return Err("choose an ISO for the automatic installation".into());
            }
        }
        if vm.windows_guest {
            // Fetch the drivers for Windows in the background already.
            s.guest_dl.ensure(s.store.root());
        }
        let pw = req.encrypt_password.filter(|p| !p.is_empty());
        let mut vm = s.store.create_with_password(vm, &s.loc, pw.as_deref()).map_err(err)?;
        if let Some(u) = &req.unattended {
            let res = unattend::prepare(&vm, &s.store.vm_dir(&vm.id), u).and_then(|_| {
                vm.unattended_pending = true;
                s.store.save(&vm)
            });
            if let Err(e) = res {
                let _ = s.store.delete(&vm.id);
                return Err(err(e));
            }
        }
        Ok(vm)
    })
    .await
}

/// Does the ISO recognise an automatic installation? (Windows, Ubuntu, Debian or nothing)
#[tauri::command]
fn detect_installer(path: String) -> Option<unattend::Installer> {
    unattend::detect(std::path::Path::new(&path)).ok().flatten()
}

#[tauri::command]
fn list_regions() -> Vec<unattend::Region> {
    unattend::regions()
}

/// Start a VM. `window = true` opens a separate QEMU window, otherwise
/// the image appears in the app itself.
#[tauri::command]
async fn start_vm(app: tauri::AppHandle, id: String, boot_iso: bool, window: Option<bool>, password: Option<String>) -> Result<RuntimeInfo, String> {
    // Starting can take a moment (swtpm, fallback to TCG); not on the UI thread.
    tauri::async_runtime::spawn_blocking(move || {
        let s = app.state::<AppState>();
        let mode = if window.unwrap_or(false) { DisplayMode::Window } else { DisplayMode::InApp };
        start_now(&s, &id, boot_iso, mode, password)
    })
    .await
    .map_err(err)?
}

/// Counts a starting VM as long as it exists.
struct Starting<'a>(&'a std::sync::atomic::AtomicUsize);
impl Drop for Starting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

fn start_now(s: &AppState, id: &str, boot_iso: bool, mode: DisplayMode, password: Option<String>) -> Result<RuntimeInfo, String> {
    use std::sync::atomic::Ordering;
    if s.closing.load(Ordering::SeqCst) {
        return Err("YorVM is closing; no VMs start any more".into());
    }
    s.starting.fetch_add(1, Ordering::SeqCst);
    let _starting = Starting(&s.starting);
    s.reap();
    if s.running.lock().unwrap().contains_key(id) {
        return Err("VM is already running".into());
    }
    let vm = s.store.get(id).map_err(err)?;
    let run = s.start(&vm, boot_iso, mode, password.as_deref()).map_err(err)?;
    if let (true, Some(pw)) = (vm.encrypted, password) {
        s.passwords.lock().unwrap().insert(id.to_string(), pw);
    }
    let info = run.info.clone();
    s.running.lock().unwrap().insert(id.to_string(), run);
    // Multiple screens: prepare the layout for the agent in the VM.
    if s.store.get(id).map(|v| v.effective_screens() > 1).unwrap_or(false) {
        s.with_agent(id, |_| ());
    }
    // Started while YorVM is closing: shut down along straight away.
    if s.closing.load(Ordering::SeqCst) {
        if let Ok(Some(mut q)) = s.qmp(id) {
            let _ = q.powerdown();
        }
    }
    Ok(info)
}

#[tauri::command]
async fn stop_vm(app: tauri::AppHandle, id: String, force: bool) -> Result<(), String> {
    blocking(app, move |s| {
    let mut q = s.qmp(&id)?.ok_or("VM is not running")?;
    if force { q.quit().map_err(err) } else { q.powerdown().map_err(err) }
    })
    .await
}

/// Restarts the VM (like the reset button of a PC): QEMU shuts down and YorVM
/// starts a fresh process straight away. Also works where a reset within the same
/// proces faalt (WHPX op Windows).
#[tauri::command]
async fn reset_vm(app: tauri::AppHandle, id: String) -> Result<(), String> {
    blocking(app, move |s| reset_now(s, &id)).await
}

fn reset_now(s: &AppState, id: &str) -> Result<(), String> {
    let mut q = s.qmp(id)?.ok_or("VM is not running")?;
    q.reset().map_err(err)?;
    drop(q);
    // Wait until the old process is gone, then restart straight away.
    for _ in 0..100 {
        let gone = s.running.lock().unwrap().get_mut(id).is_none_or(|v| !v.alive());
        if gone {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    s.reap();
    if s.running.lock().unwrap().contains_key(id) {
        Ok(())
    } else {
        Err("restart failed; see qemu.log in the folder of the VM".into())
    }
}

/// Path to the QEMU log file of a VM (for troubleshooting).
#[tauri::command]
async fn log_path(app: tauri::AppHandle, id: String) -> Result<String, String> {
    blocking(app, move |s| {
        Ok({
    s.store.vm_dir(&id).join("qemu.log").display().to_string()
        })
    })
    .await
}

#[tauri::command]
async fn pause_vm(app: tauri::AppHandle, id: String, pause: bool) -> Result<(), String> {
    blocking(app, move |s| {
    let mut q = s.qmp(&id)?.ok_or("VM is not running")?;
    if pause { q.pause().map_err(err) } else { q.resume().map_err(err) }
    })
    .await
}

/// Send Ctrl+Alt+Del (cannot be done via the keyboard: the OS catches it).
#[tauri::command]
async fn send_ctrl_alt_del(app: tauri::AppHandle, id: String) -> Result<(), String> {
    blocking(app, move |s| {
    let mut q = s.qmp(&id)?.ok_or("VM is not running")?;
    q.execute(
        "send-key",
        Some(serde_json::json!({ "keys": [
            {"type": "qcode", "data": "ctrl"}, {"type": "qcode", "data": "alt"}, {"type": "qcode", "data": "delete"}
        ]})),
    )
    .map(|_| ())
    .map_err(err)
    })
    .await
}

#[tauri::command]
async fn list_snapshots(app: tauri::AppHandle, id: String) -> Result<Vec<String>, String> {
    blocking(app, move |s| {
    s.store.list_snapshots(&id, &s.loc).map_err(err)
    })
    .await
}

/// Snapshots als boom (met ouder en "je bent hier").
#[tauri::command]
async fn snapshot_tree(app: tauri::AppHandle, id: String) -> Result<Vec<yorvm_core::store::SnapNode>, String> {
    blocking(app, move |s| {
    s.store.snapshot_tree(&id, &s.loc).map_err(err)
    })
    .await
}

/// Create/restore/delete a snapshot. Live via QMP if the VM runs,
/// anders offline via qemu-img.
#[tauri::command]
async fn snapshot(app: tauri::AppHandle, id: String, action: String, name: String, password: Option<String>) -> Result<Option<String>, String> {
    blocking(app, move |s| snapshot_now(s, &id, &action, &name, password.as_deref())).await
}

/// Returns an extra message if something went differently than normal (e.g. a
/// snapshot without working memory because the hypervisor cannot keep it).
fn snapshot_now(s: &AppState, id: &str, action: &str, name: &str, password: Option<&str>) -> Result<Option<String>, String> {
    let mut note = None;
    match s.qmp(id)? {
        Some(mut q) => {
            match action {
                "create" => {
                    if !q.save_snapshot_live(name).map_err(err)? {
                        note = Some("Snapshot made of the disk, without working memory: this computer (Windows Hypervisor Platform) cannot keep the memory of a running VM. Restoring then starts the VM again from that disk.".to_string());
                    }
                }
                "apply" => {
                    // A snapshot without working memory can only be restored when the VM is off.
                    let target_has_memory = s.store.snapshot_tree(id, &s.loc).ok()
                        .and_then(|t| t.into_iter().find(|n| n.name == name))
                        .is_none_or(|n| n.with_memory);
                    if !target_has_memory {
                        return Err(format!("\"{name}\" has no working memory and can only be restored when the VM is off. Turn the VM off and restore afterwards."));
                    }
                    // Vangnet: eerst de huidige toestand bewaren
                    let safety = yorvm_core::store::safety_snapshot_name();
                    q.save_snapshot_live(&safety).map_err(err)?;
                    s.store.snapshot_event(id, "create", &safety);
                    q.load_snapshot(name).map_err(|e| {
                        if yorvm_core::qmp::is_state_blocked(&e) {
                            "This computer cannot restore a running VM (Windows Hypervisor Platform keeps no working memory). Turn the VM off and restore afterwards; the safety net has already been made.".to_string()
                        } else {
                            err(e)
                        }
                    })?
                }
                "delete" => {
                    q.delete_snapshot_live(name).map_err(err)?;
                }
                _ => return Err("onbekende actie".into()),
            }
            s.store.snapshot_event(id, action, name);
            Ok(note)
        }
        None if action == "apply" => s.store.apply_snapshot_safely_with_password(id, name, &s.loc, password).map(|_| None).map_err(err),
        None => s.store.offline_snapshot_with_password(id, action, name, &s.loc, password).map(|_| None).map_err(err),
    }
}

#[tauri::command]
async fn delete_vm(app: tauri::AppHandle, id: String) -> Result<(), String> {
    blocking(app, move |s| {
    ensure_stopped(s, &id)?;
    s.store.delete_and_gc(&id, &s.loc).map_err(err)
    })
    .await
}

fn ensure_stopped(s: &AppState, id: &str) -> Result<(), String> {
    s.reap();
    if s.running.lock().unwrap().contains_key(id) {
        return Err("stop the VM first".into());
    }
    Ok(())
}

/// Voer zwaar werk (schijven omzetten) uit buiten de UI-thread.
async fn blocking<T: Send + 'static>(
    app: tauri::AppHandle,
    f: impl FnOnce(&AppState) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || f(&app.state::<AppState>())).await.map_err(err)?
}

#[tauri::command]
async fn get_vm(app: tauri::AppHandle, id: String) -> Result<VmConfig, String> {
    blocking(app, move |s| {
    s.store.get(&id).map_err(err)
    })
    .await
}

#[tauri::command]
async fn update_vm(app: tauri::AppHandle, config: VmConfig, password: Option<String>) -> Result<VmConfig, String> {
    blocking(app, move |s| {
        ensure_stopped(s, &config.id)?;
        s.store.update_with_password(&config, &s.loc, password.as_deref()).map_err(err)
    })
    .await
}

#[tauri::command]
async fn clone_vm(app: tauri::AppHandle, id: String, name: String, linked: bool, password: Option<String>) -> Result<VmConfig, String> {
    blocking(app, move |s| {
        ensure_stopped(s, &id)?;
        s.store.clone_vm_with_password(&id, &name, linked, &s.loc, password.as_deref()).map_err(err)
    })
    .await
}

/// Schijf versleutelen of ontsleutelen.
#[tauri::command]
async fn set_encryption(app: tauri::AppHandle, id: String, encrypt: bool, password: String) -> Result<VmConfig, String> {
    blocking(app, move |s| {
        ensure_stopped(s, &id)?;
        s.store.set_encryption(&id, encrypt, &password, &s.loc).map_err(err)
    })
    .await
}

fn scratch_dir(s: &AppState) -> std::path::PathBuf {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    s.store.root().join(".import-tmp").join(t.to_string())
}

#[tauri::command]
async fn inspect_import(app: tauri::AppHandle, path: String) -> Result<import::ImportPlan, String> {
    blocking(app, move |s| {
        let scratch = scratch_dir(s);
        let plan = import::inspect(std::path::Path::new(&path), &scratch).map(|mut p| {
            import::check_disks(&s.loc, &mut p);
            p
        });
        let _ = std::fs::remove_dir_all(&scratch);
        plan.map_err(err)
    })
    .await
}

#[tauri::command]
async fn import_vm(app: tauri::AppHandle, path: String, name: String) -> Result<VmConfig, String> {
    blocking(app, move |s| {
        let scratch = scratch_dir(s);
        let result = import::inspect(std::path::Path::new(&path), &scratch)
            .and_then(|plan| import::import(&plan, &name, &s.store, &s.loc))
            .map_err(err);
        let _ = std::fs::remove_dir_all(&scratch);
        result
    })
    .await
}

/// Copy dragged files to the exchange folder of the VM.
#[tauri::command]
async fn drop_files(app: tauri::AppHandle, id: String, paths: Vec<String>) -> Result<Vec<String>, String> {
    blocking(app, move |s| {
        let vm = s.store.get(&id).map_err(err)?;
        if !vm.exchange {
            return Err("turn on the exchange folder under Settings (Display tab), with the VM off".into());
        }
        let paths: Vec<std::path::PathBuf> = paths.into_iter().map(Into::into).collect();
        yorvm_core::exchange::copy_in(&s.store.vm_dir(&id), &paths).map_err(err)
    })
    .await
}

/// Test start on a throwaway copy (see `yorvm_core::teststart`).
#[tauri::command]
async fn test_start_vm(app: tauri::AppHandle, id: String) -> Result<yorvm_core::teststart::TestStart, String> {
    blocking(app, move |s| {
        ensure_stopped(s, &id)?;
        let tmp = s.store.root().join(".import-tmp").join(format!("test-{id}"));
        let _ = std::fs::remove_dir_all(&tmp);
        let result = yorvm_core::teststart::test_start(&s.store, &id, &s.loc, &s.host, &tmp, std::time::Duration::from_secs(45));
        let _ = std::fs::remove_dir_all(&tmp);
        result.map_err(err)
    })
    .await
}

/// Applies a repair recipe (only settings) and returns the VM.
#[tauri::command]
async fn apply_recipe(app: tauri::AppHandle, id: String, change: yorvm_core::teststart::RecipeChange) -> Result<VmConfig, String> {
    blocking(app, move |s| {
        ensure_stopped(s, &id)?;
        let mut vm = s.store.get(&id).map_err(err)?;
        yorvm_core::teststart::Recipe { change, title: String::new(), why: String::new() }.apply(&mut vm);
        s.store.update(&vm, &s.loc).map_err(err)
    })
    .await
}

#[tauri::command]
async fn export_vm(app: tauri::AppHandle, id: String, format: disk::ExportFormat, dest: String, password: Option<String>) -> Result<(), String> {
    blocking(app, move |s| {
        ensure_stopped(s, &id)?;
        s.store.export_disk_with_password(&id, std::path::Path::new(&dest), format, &s.loc, password.as_deref()).map_err(err)
    })
    .await
}

#[tauri::command]
async fn check_disk(app: tauri::AppHandle, id: String, repair: bool, password: Option<String>) -> Result<disk::CheckReport, String> {
    blocking(app, move |s| {
        ensure_stopped(s, &id)?;
        let vm = s.store.get(&id).map_err(err)?;
        let key = s.store.key_for(&vm, password.as_deref(), &s.loc).map_err(err)?;
        disk::check_with_key(&s.loc, &s.store.disk_path(&id), key.as_ref(), repair).map_err(err)
    })
    .await
}

// ---------- YorNet (eigen virtuele netwerken) ----------

#[derive(Serialize)]
struct YorNetView {
    #[serde(flatten)]
    net: YorNet,
    gateway: String,
    netmask: String,
    dhcp_start: String,
    status: YorNetStatus,
    /// VMs that use this network (name)
    used_by: Vec<String>,
}

fn net_users(s: &AppState, id: &str) -> Vec<String> {
    s.store
        .list()
        .unwrap_or_default()
        .into_iter()
        .filter(|vm| vm.nics().iter().any(|n| matches!(n, yorvm_core::vm::NetMode::Yornet(x) if x == id)))
        .map(|vm| vm.name)
        .collect()
}

#[tauri::command]
async fn list_yornets(app: tauri::AppHandle) -> Result<Vec<YorNetView>, String> {
    blocking(app, move |s| {
    Ok(s.net_store
        .list()
        .map_err(err)?
        .into_iter()
        .map(|n| YorNetView {
            gateway: n.gateway().to_string(),
            netmask: n.netmask().to_string(),
            dhcp_start: n.dhcp_start().to_string(),
            status: s.nets.status(&n.id),
            used_by: net_users(s, &n.id),
            net: n,
        })
        .collect())
    })
    .await
}

#[tauri::command]
async fn create_yornet(app: tauri::AppHandle, kind: YorNetKind, name: Option<String>) -> Result<YorNet, String> {
    blocking(app, move |s| {
    s.net_store.create(kind, name).map_err(err)
    })
    .await
}

/// Change a network; if it runs, the router gets the new settings straight away.
#[tauri::command]
async fn update_yornet(app: tauri::AppHandle, net: YorNet) -> Result<(), String> {
    blocking(app, move |s| {
    s.net_store.update(&net).map_err(err)?;
    s.nets.apply(&net, &s.loc, &s.host).map_err(err)
    })
    .await
}

#[tauri::command]
async fn delete_yornet(app: tauri::AppHandle, id: String) -> Result<(), String> {
    blocking(app, move |s| {
    let users = net_users(s, &id);
    if !users.is_empty() {
        return Err(format!("still in use by: {}", users.join(", ")));
    }
    s.nets.stop(&id);
    s.net_store.delete(&id).map_err(err)
    })
    .await
}

#[tauri::command]
async fn reset_yornets(app: tauri::AppHandle) -> Result<(), String> {
    blocking(app, move |s| {
    s.reap();
    if !s.running.lock().unwrap().is_empty() {
        return Err("stop all VMs first".into());
    }
    s.nets.stop_all();
    s.net_store.reset().map_err(err)
    })
    .await
}

#[tauri::command]
async fn bridge_info(app: tauri::AppHandle) -> Result<devices::BridgeInfo, String> {
    blocking(app, move |s| {
        Ok({
    devices::bridges(&s.host)
        })
    })
    .await
}

/// Status of the drivers for Windows VMs (virtio-win CD).
#[tauri::command]
fn guest_tools_status(s: State<AppState>) -> yorvm_core::guest::DownloadStatus {
    // Not ready yet (e.g. no internet earlier): try again, with a wait.
    s.guest_dl.ensure(s.store.root());
    s.guest_dl.status(s.store.root())
}

// ---------- Systeemcontrole: alles wat de host nodig heeft ----------

#[tauri::command]
async fn host_checks(app: tauri::AppHandle) -> Result<Vec<yorvm_core::hostsetup::Check>, String> {
    blocking(app, |s| Ok(yorvm_core::hostsetup::checks(&s.host, &s.loc))).await
}

#[derive(Serialize)]
struct SelftestView {
    report: yorvm_core::selftest::Report,
    text: String,
    saved: Option<String>,
}

/// Self-test of this computer; the report also goes to the desktop.
#[tauri::command]
async fn run_selftest(app: tauri::AppHandle) -> Result<SelftestView, String> {
    let version = app.package_info().version.to_string();
    blocking(app, move |s| {
        let report = yorvm_core::selftest::run(&s.loc, &s.host, &version, &|_| {});
        let saved = yorvm_core::selftest::save_to_desktop(&report).ok().map(|p| p.display().to_string());
        Ok(SelftestView { text: report.text(), report, saved })
    })
    .await
}

/// Solve everything that can be done automatically (one permission window of the OS).
#[tauri::command]
async fn host_fix(app: tauri::AppHandle) -> Result<Vec<yorvm_core::hostsetup::Check>, String> {
    blocking(app, |s| {
        yorvm_core::hostsetup::fix(&s.host).map_err(err)?;
        Ok(yorvm_core::hostsetup::checks(&s.host, &s.loc))
    })
    .await
}

// ---------- USB ----------

#[derive(Serialize)]
struct PciView {
    /// Only a Linux host can pass on PCI devices.
    available: bool,
    iommu: bool,
    devices: Vec<yorvm_core::pci::HostPciDevice>,
    help: &'static str,
}

/// PCI devices of the host (Linux), with per device whether it is ready.
#[tauri::command]
async fn host_pci(app: tauri::AppHandle) -> Result<PciView, String> {
    blocking(app, |s| {
        let available = s.host.os == yorvm_core::host::HostOs::Linux;
        let root = yorvm_core::pci::host_root();
        Ok(PciView {
            available,
            iommu: available && yorvm_core::pci::iommu_enabled(&root),
            devices: if available { yorvm_core::pci::scan(&root) } else { Vec::new() },
            help: yorvm_core::pci::HELP,
        })
    })
    .await
}

/// Commands to bind a device to vfio-pci (the user runs them themselves).
#[tauri::command]
fn pci_bind_commands(address: String) -> Result<String, String> {
    if !yorvm_core::pci::valid_address(&address) {
        return Err("ongeldig PCI-adres".into());
    }
    Ok(yorvm_core::pci::bind_commands(&address))
}

#[derive(Serialize)]
struct UsbView {
    devices: Vec<devices::HostUsbDevice>,
    help: &'static str,
}

#[tauri::command]
async fn host_usb(app: tauri::AppHandle) -> Result<UsbView, String> {
    blocking(app, |s| Ok(UsbView { devices: devices::usb_devices(), help: devices::usb_help(s.host.os) })).await
}

/// Give a USB device to a running VM now (or take it back).
/// Windows: via UsbDk + usbredirect (x64) of usbipd-win + de eigen USB/IP-brug
/// (ARM64); the device is lent and comes back by itself afterwards.
/// Elders via QEMU's usb-host.
#[tauri::command]
async fn usb_live(app: tauri::AppHandle, id: String, vendor_id: u16, product_id: u16, attach: bool) -> Result<(), String> {
    blocking(app, move |s| {
        let mut q = s.qmp(&id)?.ok_or("VM is not running")?;
        let dev = yorvm_core::vm::UsbDevice { vendor_id, product_id, name: String::new() };
        let mode = s.running.lock().unwrap().get(&id).and_then(|r| r.info.usb_mode.clone());
        let backend = match mode.as_deref() {
            Some("redir") => Some(yorvm_core::usbredir::Backend::UsbDk),
            Some("usbip") => Some(yorvm_core::usbredir::Backend::UsbIp),
            _ => None,
        };
        let redir = backend.is_some();
        // macOS: USB sticks as disk (macOS otherwise keeps storage to itself)
        use yorvm_core::macusb;
        if attach {
            if let Some(disk) = macusb::disk_for(&dev) {
                macusb::prepare(&disk).map_err(err)?;
                let raw = macusb::raw_path(&disk);
                let res = q
                    .execute("blockdev-add", Some(macusb::qmp_blockdev_add(&dev, &raw)))
                    .and_then(|_| q.execute("device_add", Some(macusb::qmp_device_add(&dev))));
                if let Err(e) = res {
                    macusb::release(&disk);
                    return Err(err(e));
                }
                if let Some(r) = s.running.lock().unwrap().get_mut(&id) {
                    r.usb_disks.insert(dev.qemu_id(), disk);
                }
                return Ok(());
            }
        } else if let Some(disk) = s.running.lock().unwrap().get_mut(&id).and_then(|r| r.usb_disks.remove(&dev.qemu_id())) {
            let _ = q.execute("device_del", Some(serde_json::json!({ "id": dev.qemu_id() })));
            std::thread::sleep(std::time::Duration::from_millis(500));
            let _ = q.execute("blockdev-del", Some(serde_json::json!({ "node-name": format!("disk-{}", dev.qemu_id()) })));
            macusb::release(&disk);
            return Ok(());
        }
        if !redir {
            return if attach {
                q.execute(
                    "device_add",
                    Some(serde_json::json!({
                        "driver": "usb-host", "id": dev.qemu_id(), "bus": "xhci.0",
                        "vendorid": vendor_id, "productid": product_id
                    })),
                )
                .map(|_| ())
                .map_err(err)
            } else {
                q.execute("device_del", Some(serde_json::json!({ "id": dev.qemu_id() }))).map(|_| ()).map_err(err)
            };
        }
        use yorvm_core::usbredir;
        if attach {
            let port = qemu::free_port().map_err(err)?;
            q.execute("chardev-add", Some(usbredir::qmp_chardev_add(&dev, port))).map_err(err)?;
            if let Err(e) = q.execute("device_add", Some(usbredir::qmp_device_add(&dev))) {
                let _ = q.execute("chardev-remove", Some(serde_json::json!({ "id": usbredir::chardev_id(&dev) })));
                return Err(err(e));
            }
            let lent = match usbredir::spawn(&s.loc, &dev, port, backend.unwrap_or(usbredir::Backend::UsbDk)) {
                Ok(l) => l,
                Err(e) => {
                    let _ = q.execute("device_del", Some(serde_json::json!({ "id": dev.qemu_id() })));
                    std::thread::sleep(std::time::Duration::from_millis(300));
                    let _ = q.execute("chardev-remove", Some(serde_json::json!({ "id": usbredir::chardev_id(&dev) })));
                    return Err(err(e));
                }
            };
            if let Some(r) = s.running.lock().unwrap().get_mut(&id) {
                r.usb_redirs.insert(dev.qemu_id(), lent);
            }
            Ok(())
        } else {
            // First stop the loan: Windows then gets the device back.
            if let Some(mut l) = s.running.lock().unwrap().get_mut(&id).and_then(|r| r.usb_redirs.remove(&dev.qemu_id())) {
                l.stop();
            }
            let _ = q.execute("device_del", Some(serde_json::json!({ "id": dev.qemu_id() })));
            std::thread::sleep(std::time::Duration::from_millis(300));
            let _ = q.execute("chardev-remove", Some(serde_json::json!({ "id": usbredir::chardev_id(&dev) })));
            Ok(())
        }
    })
    .await
}

// ---------- Lokale REST-API ----------

struct AppApi(tauri::AppHandle);

impl yorvm_core::restapi::ApiBackend for AppApi {
    fn list(&self) -> Result<serde_json::Value, yorvm_core::restapi::ApiError> {
        let s = self.0.state::<AppState>();
        s.reap();
        let running: Vec<String> = s.running.lock().unwrap().keys().cloned().collect();
        let vms = s.store.list().map_err(|e| ApiError::Bad(err(e)))?;
        Ok(serde_json::Value::Array(
            vms.iter()
                .map(|v| serde_json::json!({
                    "id": v.id, "name": v.name, "running": running.contains(&v.id),
                    "arch": v.arch, "cpus": v.cpus, "memory_mb": v.memory_mb, "encrypted": v.encrypted,
                }))
                .collect(),
        ))
    }

    fn get(&self, id: &str) -> Result<serde_json::Value, ApiError> {
        let s = self.0.state::<AppState>();
        s.reap();
        let vm = s.store.get(id).map_err(|_| ApiError::NotFound("VM not found".into()))?;
        let rt = s.running.lock().unwrap().get(id).map(|r| r.info.clone());
        let mut v = serde_json::to_value(&vm).map_err(|e| ApiError::Bad(err(e)))?;
        v["running"] = rt.is_some().into();
        if let Some(r) = rt {
            v["accelerator"] = r.accelerator.into();
        }
        Ok(v)
    }

    fn action(&self, id: &str, action: &str, body: &serde_json::Value) -> Result<serde_json::Value, ApiError> {
        let s = self.0.state::<AppState>();
        let vm = s.store.get(id).map_err(|_| ApiError::NotFound("VM not found".into()))?;
        let bad = ApiError::Bad;
        match action {
            "start" => {
                if vm.encrypted {
                    return Err(bad("an encrypted VM does not start via the API; start it in the app".into()));
                }
                let mode = if body["headless"].as_bool().unwrap_or(false) { DisplayMode::Headless } else { DisplayMode::InApp };
                start_now(&s, id, body["boot_iso"].as_bool().unwrap_or(false), mode, None).map_err(bad)?;
            }
            "stop" | "force-stop" | "pause" | "resume" => {
                let mut q = s.qmp(id).map_err(bad)?.ok_or_else(|| ApiError::Bad("VM is not running".into()))?;
                match action {
                    "stop" => q.powerdown(),
                    "force-stop" => q.quit(),
                    "pause" => q.pause(),
                    _ => q.resume(),
                }
                .map_err(|e| ApiError::Bad(err(e)))?;
            }
            "reset" => reset_now(&s, id).map_err(bad)?,
            _ => return Err(ApiError::NotFound("onbekende actie".into())),
        }
        Ok(serde_json::json!({ "ok": true }))
    }

    fn snapshots(&self, id: &str) -> Result<serde_json::Value, ApiError> {
        let s = self.0.state::<AppState>();
        s.store.get(id).map_err(|_| ApiError::NotFound("VM not found".into()))?;
        let names = s.store.list_snapshots(id, &s.loc).map_err(|e| ApiError::Bad(err(e)))?;
        Ok(serde_json::json!(names))
    }

    fn screen(&self, id: &str) -> Result<serde_json::Value, ApiError> {
        let s = self.0.state::<AppState>();
        s.reap();
        let vnc = s.running.lock().unwrap().get(id).and_then(|r| r.info.vnc.clone());
        let vnc = vnc.ok_or_else(|| ApiError::NotFound("VM is not running in the app".into()))?;
        serde_json::to_value(&vnc).map_err(|e| ApiError::Bad(err(e)))
    }

    fn snapshot(&self, id: &str, action: &str, name: &str) -> Result<serde_json::Value, ApiError> {
        let s = self.0.state::<AppState>();
        let vm = s.store.get(id).map_err(|_| ApiError::NotFound("VM not found".into()))?;
        if vm.encrypted {
            return Err(ApiError::Bad("an encrypted VM needs a password; use the app".into()));
        }
        snapshot_now(&s, id, action, name, None).map_err(ApiError::Bad)?;
        Ok(serde_json::json!({ "ok": true }))
    }
}

use yorvm_core::restapi::ApiError;

#[derive(Serialize)]
struct ApiView {
    enabled: bool,
    running: bool,
    port: u16,
    token: String,
    url: String,
}

fn api_view(s: &AppState) -> Result<ApiView, String> {
    let c = yorvm_core::restapi::ApiConfig::load(s.store.root()).map_err(err)?;
    let running = s.api.lock().unwrap().is_some();
    Ok(ApiView { enabled: c.enabled, running, port: c.port, url: format!("http://127.0.0.1:{}/v1", c.port), token: c.token })
}

/// Turn the API on or off according to the configuration file.
fn apply_api(app: &tauri::AppHandle) -> Result<(), String> {
    let s = app.state::<AppState>();
    let c = yorvm_core::restapi::ApiConfig::load(s.store.root()).map_err(err)?;
    let mut slot = s.api.lock().unwrap();
    *slot = None; // stopt een draaiende server
    if c.enabled {
        let srv = yorvm_core::restapi::ApiServer::start(c.port, c.token, std::sync::Arc::new(AppApi(app.clone()))).map_err(err)?;
        *slot = Some(srv);
    }
    Ok(())
}

#[tauri::command]
async fn get_api(app: tauri::AppHandle) -> Result<ApiView, String> {
    blocking(app, |s| api_view(s)).await
}

/// `enabled` zet de API aan of uit; `rotate` maakt een nieuw token.
#[tauri::command]
async fn set_api(app: tauri::AppHandle, enabled: bool, rotate: bool) -> Result<ApiView, String> {
    let handle = app.clone();
    blocking(app, move |s| {
        let mut c = yorvm_core::restapi::ApiConfig::load(s.store.root()).map_err(err)?;
        c.enabled = enabled;
        if rotate {
            c.rotate();
        }
        c.save(s.store.root()).map_err(err)?;
        let result = apply_api(&handle);
        if result.is_err() {
            // Port in use or similar: back to off, so that the switch tells the truth.
            c.enabled = false;
            let _ = c.save(s.store.root());
        }
        result?;
        api_view(s)
    })
    .await
}

/// Close YorVM after confirmation (running VMs are stopped).
/// Stop all running VMs before closing YorVM. Gracefully = press the
/// power button (the operating system shuts itself down); hard = the
/// QEMU process ends straight away. Returns how many VMs are still running.
#[tauri::command]
async fn stop_all(app: tauri::AppHandle, force: bool) -> Result<usize, String> {
    blocking(app, move |s| {
        s.closing.store(true, std::sync::atomic::Ordering::SeqCst);
        s.reap();
        if force {
            for v in s.running.lock().unwrap().values_mut() {
                let _ = v.qemu.kill();
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
        } else {
            let ids: Vec<String> = s.running.lock().unwrap().keys().cloned().collect();
            for id in ids {
                if let Ok(Some(mut q)) = s.qmp(&id) {
                    let _ = q.powerdown();
                }
            }
        }
        s.reap();
        Ok(s.vm_count())
    })
    .await
}

/// Seamless (whole VM): place the window `target` exactly over the work area
/// of the screen on which `source` (the main window) stands, in physical pixels.
/// Returns the size in logical pixels (the VM gets that). Calculating in the
/// web page went wrong with two screens with a different scale (F53).
#[tauri::command]
fn seamless_cover(app: tauri::AppHandle, source: String, target: String) -> Option<(u32, u32)> {
    let src = app.get_webview_window(&source)?;
    let dst = app.get_webview_window(&target)?;
    let mon = src.current_monitor().ok().flatten().or_else(|| src.primary_monitor().ok().flatten())?;
    let area = mon.work_area();
    let scale = mon.scale_factor();
    dst.set_position(tauri::PhysicalPosition::new(area.position.x, area.position.y)).ok()?;
    dst.set_size(tauri::PhysicalSize::new(area.size.width, area.size.height)).ok()?;
    Some(((area.size.width as f64 / scale).floor() as u32, (area.size.height as f64 / scale).floor() as u32))
}

/// Tear off a window: place the new window (`w` x `h` logical pixels) somewhere
/// where YorVM is not: first another screen, then next to YorVM.
/// Returns `false` if there is no free place (it then stands in the middle of the screen
/// of YorVM and the app minimises itself).
#[tauri::command]
fn seamless_place(app: tauri::AppHandle, source: String, target: String, w: f64, h: f64) -> bool {
    let (Some(src), Some(dst)) = (app.get_webview_window(&source), app.get_webview_window(&target)) else { return false };
    let (Ok(p), Ok(sz)) = (src.outer_position(), src.outer_size()) else { return false };
    let main = (p.x, p.y, p.x + sz.width as i32, p.y + sz.height as i32);
    let Ok(mons) = app.available_monitors() else { return false };
    let put = |mon: &tauri::Monitor, x: Option<i32>| {
        let a = mon.work_area();
        let s = mon.scale_factor();
        let (pw, ph) = ((w * s).round() as i32, (h * s).round() as i32);
        let (ax, ay, aw, ah) = (a.position.x, a.position.y, a.size.width as i32, a.size.height as i32);
        let x = x.unwrap_or(ax + (aw - pw).max(0) / 2);
        let y = ay + (ah - ph).max(0) / 2;
        let _ = dst.set_size(tauri::PhysicalSize::new(pw.max(1) as u32, ph.max(1) as u32));
        let _ = dst.set_position(tauri::PhysicalPosition::new(x, y));
    };
    let center = ((main.0 + main.2) / 2, (main.1 + main.3) / 2);
    let on = |m: &tauri::Monitor| {
        let a = m.work_area();
        center.0 >= a.position.x && center.0 < a.position.x + a.size.width as i32 && center.1 >= a.position.y && center.1 < a.position.y + a.size.height as i32
    };
    // 1. A screen where YorVM does not stand.
    if let Some(m) = mons.iter().find(|m| !on(m)) {
        put(m, None);
        return true;
    }
    // 2. Next to YorVM on the same screen.
    if let Some(m) = mons.iter().find(|m| on(m)).or(mons.first()) {
        let a = m.work_area();
        let pw = (w * m.scale_factor()).round() as i32;
        let (l, r) = (a.position.x, a.position.x + a.size.width as i32);
        if r - main.2 >= pw {
            put(m, Some(main.2 + (r - main.2 - pw) / 2));
            return true;
        }
        if main.0 - l >= pw {
            put(m, Some(l + (main.0 - l - pw) / 2));
            return true;
        }
        put(m, None);
    }
    false
}

/// Seamless: cut the window out in the shape of the windows of the VM
/// (rectangles x, y, width, height in logical pixels relative to the window).
/// Outside that shape the window does not exist: no image and no mouse. Returns
/// `false` where this is not possible (now only Windows); the app then falls back to a
/// window per VM window.
#[tauri::command]
fn set_window_region(app: tauri::AppHandle, label: String, rects: Vec<[i32; 4]>) -> bool {
    let Some(w) = app.get_webview_window(&label) else { return false };
    #[cfg(windows)]
    {
        let Ok(hwnd) = w.hwnd() else { return false };
        let scale = w.scale_factor().unwrap_or(1.0);
        winregion::apply(hwnd.0 as usize, &rects, scale)
    }
    #[cfg(not(windows))]
    {
        let _ = (w, rects);
        false
    }
}

#[cfg(windows)]
mod winregion {
    use std::ffi::c_void;

    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn CreateRectRgn(l: i32, t: i32, r: i32, b: i32) -> *mut c_void;
        fn CombineRgn(dst: *mut c_void, a: *mut c_void, b: *mut c_void, mode: i32) -> i32;
        fn DeleteObject(o: *mut c_void) -> i32;
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetWindowRgn(hwnd: *mut c_void, rgn: *mut c_void, redraw: i32) -> i32;
    }
    const RGN_OR: i32 = 2;

    pub fn apply(hwnd: usize, rects: &[[i32; 4]], scale: f64) -> bool {
        let px = |v: i32, up: bool| -> i32 {
            let f = v as f64 * scale;
            if up { f.ceil() as i32 } else { f.floor() as i32 }
        };
        unsafe {
            // Empty start; without windows the whole window is invisible.
            let total = CreateRectRgn(0, 0, 0, 0);
            if total.is_null() {
                return false;
            }
            for r in rects.iter().take(256) {
                let one = CreateRectRgn(px(r[0], false), px(r[1], false), px(r[0] + r[2], true), px(r[1] + r[3], true));
                if !one.is_null() {
                    CombineRgn(total, total, one, RGN_OR);
                    DeleteObject(one);
                }
            }
            // After SetWindowRgn the region belongs to Windows: do not release it yourself.
            if SetWindowRgn(hwnd as *mut c_void, total, 1) == 0 {
                DeleteObject(total);
                return false;
            }
            true
        }
    }
}

/// Closing cancelled: VMs may start again.
#[tauri::command]
fn cancel_quit(app: tauri::AppHandle) {
    app.state::<AppState>().closing.store(false, std::sync::atomic::Ordering::SeqCst);
}

/// How many VMs are still running (for the wait when closing).
#[tauri::command]
async fn running_count(app: tauri::AppHandle) -> Result<usize, String> {
    blocking(app, move |s| {
        s.reap();
        Ok(s.vm_count())
    })
    .await
}

#[tauri::command]
fn quit_app(app: tauri::AppHandle) {
    app.state::<AppState>().quitting.store(true, std::sync::atomic::Ordering::SeqCst);
    app.exit(0);
}

// ---------- Terminal (SSH) ----------

/// Opens a terminal on this computer with SSH to the VM. Returns the port on
/// de host terug.
#[tauri::command]
async fn open_ssh(app: tauri::AppHandle, id: String, user: String) -> Result<u16, String> {
    use yorvm_core::vm::{NetMode, Protocol};
    blocking(app, move |s| {
        if !yorvm_core::sshterm::valid_user(&user) {
            return Err("ongeldige gebruikersnaam (kleine letters, cijfers, _ en -)".into());
        }
        let vm = s.store.get(&id).map_err(err)?;
        s.reap();
        let info = s.running.lock().unwrap().get(&id).map(|r| r.info.clone()).ok_or("start the VM first")?;
        if vm.network != NetMode::Nat {
            return Err("Terminal (SSH) works with a NAT network card as the first card. With YorNet or bridged: ssh to the IP address of the VM.".into());
        }
        // Own port forwarding to 22 takes precedence; otherwise the port that YorVM
        // already set up at start (no QMP needed, so never wait).
        let port = vm
            .port_forwards
            .iter()
            .find(|p| p.guest_port == 22 && p.protocol == Protocol::Tcp)
            .map(|p| p.host_port)
            .or(info.ssh_port)
            .ok_or("restart the VM once: this start has no passage to SSH yet")?;
        let args = yorvm_core::sshterm::ssh_args(port, &user, &id).map_err(err)?;
        yorvm_core::sshterm::open(s.host.os, &args, &format!("{} (SSH)", vm.name)).map_err(err)?;
        Ok(port)
    })
    .await
}

// ---------- Seamless ----------

/// Windows of the VM (from the agent in the guest). `active` is false as long as there
/// is no agent running.
#[tauri::command]
async fn seamless_state(app: tauri::AppHandle, id: String) -> Result<yorvm_core::seamless::State, String> {
    blocking(app, move |s| {
        s.reap();
        Ok(s.with_agent(&id, |w| w.state()).unwrap_or_default())
    })
    .await
}

/// What an extra screen shows (extend, duplicate, off). Is kept and
/// sent straight to the agent in the VM if it runs.
#[tauri::command]
async fn set_screen_mode(app: tauri::AppHandle, id: String, screen: u8, mode: yorvm_core::vm::ScreenMode) -> Result<VmConfig, String> {
    blocking(app, move |s| {
        let mut vm = s.store.get(&id).map_err(err)?;
        let idx = screen.checked_sub(2).ok_or("screen 1 is always the main screen")? as usize;
        if idx + 1 >= vm.effective_screens() as usize {
            return Err("that screen does not exist in this VM".into());
        }
        vm.screen_modes = vm.screen_layout();
        vm.screen_modes[idx] = mode;
        s.store.save(&vm).map_err(err)?;
        let msg = vm.layout_message();
        s.with_agent(&id, |w| w.send(&msg));
        Ok(vm)
    })
    .await
}

// ---------- Toegang op afstand ----------

struct AppGateway(tauri::AppHandle);

impl yorvm_core::remote::GatewayBackend for AppGateway {
    fn token(&self) -> Option<String> {
        let s = self.0.state::<AppState>();
        let c = yorvm_core::restapi::ApiConfig::load(s.store.root()).ok()?;
        c.enabled.then_some(c.token)
    }
    fn api_port(&self) -> Option<u16> {
        self.0.state::<AppState>().api.lock().unwrap().as_ref().map(|a| a.port())
    }
    fn vnc_port_allowed(&self, port: u16) -> bool {
        let s = self.0.state::<AppState>();
        let running = s.running.lock().unwrap();
        running.values().filter_map(|r| r.info.vnc.as_ref()).any(|v| v.ws_port == port || v.extra_ws_ports.contains(&port))
    }
}

#[derive(Serialize)]
struct GatewayView {
    enabled: bool,
    running: bool,
    bind: String,
    port: u16,
    fingerprint: String,
    /// Pairing code for another computer (only if the gateway runs).
    code: Option<String>,
}

fn gateway_view(s: &AppState) -> Result<GatewayView, String> {
    let c = yorvm_core::remote::GatewayConfig::load(s.store.root()).map_err(err)?;
    let running = s.gateway.lock().unwrap().is_some();
    let api = yorvm_core::restapi::ApiConfig::load(s.store.root()).map_err(err)?;
    let fingerprint = c.fingerprint().map_err(err)?;
    let host = if c.bind == "0.0.0.0" { yorvm_core::remote::local_ip().unwrap_or_else(|| "127.0.0.1".into()) } else { c.bind.clone() };
    let code = running.then(|| yorvm_core::remote::pairing_code(&host, c.port, &api.token, &fingerprint));
    Ok(GatewayView { enabled: c.enabled, running, bind: c.bind, port: c.port, fingerprint, code })
}

fn apply_gateway(app: &tauri::AppHandle) -> Result<(), String> {
    let s = app.state::<AppState>();
    let c = yorvm_core::remote::GatewayConfig::load(s.store.root()).map_err(err)?;
    let mut slot = s.gateway.lock().unwrap();
    *slot = None;
    if c.enabled {
        *slot = Some(yorvm_core::remote::Gateway::start(&c, std::sync::Arc::new(AppGateway(app.clone()))).map_err(err)?);
    }
    Ok(())
}

#[tauri::command]
async fn get_gateway(app: tauri::AppHandle) -> Result<GatewayView, String> {
    blocking(app, |s| gateway_view(s)).await
}

/// Toegang op afstand aan/uit. Vraagt de REST-API (zelfde token). `rotate`
/// makes a new certificate: old pairing codes then no longer work.
#[tauri::command]
async fn set_gateway(app: tauri::AppHandle, enabled: bool, bind: String, port: u16, rotate: bool) -> Result<GatewayView, String> {
    let handle = app.clone();
    blocking(app, move |s| {
        if enabled && !yorvm_core::restapi::ApiConfig::load(s.store.root()).map_err(err)?.enabled {
            return Err("turn on the REST API first; remote access uses the same token".into());
        }
        if bind.parse::<std::net::IpAddr>().is_err() || port == 0 {
            return Err("give a valid IP address and a port".into());
        }
        let mut c = yorvm_core::remote::GatewayConfig::load(s.store.root()).map_err(err)?;
        c.enabled = enabled;
        c.bind = bind;
        c.port = port;
        if rotate {
            c.rotate_certificate().map_err(err)?;
        }
        c.save(s.store.root()).map_err(err)?;
        let result = apply_gateway(&handle);
        if result.is_err() {
            c.enabled = false;
            let _ = c.save(s.store.root());
        }
        result?;
        gateway_view(s)
    })
    .await
}

#[derive(Serialize)]
struct RemoteView {
    name: String,
    host: String,
    port: u16,
}

fn find_remote(s: &AppState, name: &str) -> Result<yorvm_core::remote::RemoteHost, String> {
    yorvm_core::remote::load_remotes(s.store.root()).into_iter().find(|r| r.name == name).ok_or_else(|| "remote computer not found".into())
}

#[tauri::command]
async fn remotes_list(app: tauri::AppHandle) -> Result<Vec<RemoteView>, String> {
    blocking(app, |s| {
        Ok(yorvm_core::remote::load_remotes(s.store.root()).into_iter().map(|r| RemoteView { name: r.name, host: r.host, port: r.port }).collect())
    })
    .await
}

/// Pair with a pairing code; tests the connection straight away.
#[tauri::command]
async fn remote_add(app: tauri::AppHandle, code: String, name: String) -> Result<(), String> {
    blocking(app, move |s| {
        let r = yorvm_core::remote::RemoteHost::parse(&code, &name).map_err(err)?;
        let (status, body) = yorvm_core::remote::api_request(&r, "GET", "/v1/vms", b"").map_err(err)?;
        if status != 200 {
            return Err(format!("de externe computer antwoordt met fout {status}: {}", body["error"].as_str().unwrap_or("")));
        }
        let mut list = yorvm_core::remote::load_remotes(s.store.root());
        list.retain(|x| x.name != r.name);
        list.push(r);
        yorvm_core::remote::save_remotes(s.store.root(), &list).map_err(err)
    })
    .await
}

#[tauri::command]
async fn remote_remove(app: tauri::AppHandle, name: String) -> Result<(), String> {
    blocking(app, move |s| {
        let mut list = yorvm_core::remote::load_remotes(s.store.root());
        list.retain(|x| x.name != name);
        s.tunnels.lock().unwrap().retain(|k, _| !k.starts_with(&format!("{name}:")));
        yorvm_core::remote::save_remotes(s.store.root(), &list).map_err(err)
    })
    .await
}

/// An API call to a remote computer (list, start, stop, ...).
#[tauri::command]
async fn remote_call(app: tauri::AppHandle, name: String, method: String, path: String) -> Result<serde_json::Value, String> {
    blocking(app, move |s| {
        let r = find_remote(s, &name)?;
        let body: &[u8] = if method == "POST" { b"{}" } else { b"" };
        let (status, v) = yorvm_core::remote::api_request(&r, &method, &path, body).map_err(err)?;
        if status != 200 {
            return Err(v["error"].as_str().unwrap_or("error from the remote computer").to_string());
        }
        Ok(v)
    })
    .await
}

#[derive(Serialize)]
struct RemoteScreen {
    password: String,
    /// Local ports (127.0.0.1) that run to the screens of the VM.
    ports: Vec<u16>,
}

/// Open tunnels to the screens of a VM on a remote computer.
#[tauri::command]
async fn remote_screen(app: tauri::AppHandle, name: String, id: String) -> Result<RemoteScreen, String> {
    blocking(app, move |s| {
        let r = find_remote(s, &name)?;
        if !id.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
            return Err("invalid VM".into());
        }
        let (status, v) = yorvm_core::remote::api_request(&r, "GET", &format!("/v1/vms/{id}/screen"), b"").map_err(err)?;
        if status != 200 {
            return Err(v["error"].as_str().unwrap_or("no screen").to_string());
        }
        let password = v["password"].as_str().unwrap_or_default().to_string();
        let mut remote_ports: Vec<u16> = vec![v["ws_port"].as_u64().unwrap_or(0) as u16];
        remote_ports.extend(v["extra_ws_ports"].as_array().into_iter().flatten().filter_map(|p| p.as_u64()).map(|p| p as u16));
        let mut tunnels = Vec::new();
        for p in remote_ports.into_iter().filter(|p| *p != 0) {
            tunnels.push(yorvm_core::remote::Tunnel::open(&r, yorvm_core::remote::Target::Vnc(p)).map_err(err)?);
        }
        let ports = tunnels.iter().map(|t| t.port()).collect();
        s.tunnels.lock().unwrap().insert(format!("{name}:{id}"), tunnels);
        Ok(RemoteScreen { password, ports })
    })
    .await
}

// ---------- Updates of YorVM itself ----------

#[derive(Serialize)]
struct UpdateView {
    version: String,
    notes: Option<String>,
}

#[tauri::command]
async fn check_update(app: tauri::AppHandle) -> Result<Option<UpdateView>, String> {
    use tauri_plugin_updater::UpdaterExt;
    let update = app.updater().map_err(err)?.check().await.map_err(err)?;
    Ok(update.map(|u| UpdateView { version: u.version.clone(), notes: u.body.clone() }))
}

/// Download, check the signature, install and restart.
#[tauri::command]
async fn install_update(app: tauri::AppHandle) -> Result<(), String> {
    use tauri_plugin_updater::UpdaterExt;
    {
        let s = app.state::<AppState>();
        s.reap();
        if !s.running.lock().unwrap().is_empty() {
            return Err("stop all VMs first; the update restarts YorVM".into());
        }
    }
    let update = app.updater().map_err(err)?.check().await.map_err(err)?.ok_or("no update available")?;
    update.download_and_install(|_, _| {}, || {}).await.map_err(err)?;
    app.restart();
}

/// Size and maximised state of the main window, kept in `window.json`.
#[derive(Serialize, serde::Deserialize, Default)]
struct WindowState {
    max: bool,
    w: u32,
    h: u32,
}

fn window_state_path(app: &tauri::AppHandle) -> std::path::PathBuf {
    app.state::<AppState>().store.root().join("window.json")
}

/// Vorige grootte herstellen en pas dan tonen: zo ziet de webview meteen de
/// right size (maximising afterwards sometimes left an empty strip at the top).
fn restore_window(app: &tauri::AppHandle) {
    let Some(w) = app.get_webview_window("main") else { return };
    let st: WindowState = std::fs::read(window_state_path(app))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    if st.max {
        let _ = w.maximize();
    } else if st.w >= 820 && st.h >= 540 {
        let _ = w.set_size(tauri::PhysicalSize::new(st.w, st.h));
        let _ = w.center();
    }
    let _ = w.show();
    let _ = w.set_focus();
}

fn save_window(window: &tauri::Window) {
    let Ok(max) = window.is_maximized() else { return };
    if window.is_minimized().unwrap_or(false) {
        return;
    }
    let path = window_state_path(window.app_handle());
    let mut st: WindowState = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    st.max = max;
    if !max {
        if let Ok(sz) = window.outer_size() {
            st.w = sz.width;
            st.h = sz.height;
        }
    }
    if let Ok(b) = serde_json::to_vec(&st) {
        let _ = std::fs::write(path, b);
    }
}

fn main() {
    let store = Store::default_location().expect("cannot create the data folder");
    let state = AppState {
        host: HostInfo::detect(),
        loc: qemu::QemuLocator::default(),
        net_store: YorNetStore::at(store.root()),
        store,
        running: Mutex::new(HashMap::new()),
        nets: YorNetManager::default(),
        passwords: Mutex::new(HashMap::new()),
        guest_dl: Default::default(),
        qmp_pool: Mutex::new(HashMap::new()),
        qmp_cv: Condvar::new(),
        api: Mutex::new(None),
        gateway: Mutex::new(None),
        tunnels: Mutex::new(HashMap::new()),
        seamless: Mutex::new(HashMap::new()),
        quitting: std::sync::atomic::AtomicBool::new(false),
        starting: std::sync::atomic::AtomicUsize::new(0),
        closing: std::sync::atomic::AtomicBool::new(false),
    };
    // Does anyone already have a Windows VM, then fetch the drivers already.
    if state.store.list().unwrap_or_default().iter().any(|v| v.windows_guest) {
        state.guest_dl.ensure(state.store.root());
    }
    let app = tauri::Builder::default()
        // Must be the first plugin: a second start of YorVM brings the
        // existing window to the front instead of an extra process.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            // Always the main window, not a loose screen or seamless window.
            if let Some(w) = app.get_webview_window("main").or_else(|| app.webview_windows().into_values().next()) {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        // Closing while a VM runs: do not close, but first let the app
        // shut down all VMs; only when everything has stopped does YorVM close.
        .setup(|app| {
            // Pass the largest screen (in logical pixels) to the core.
            if let Ok(mons) = app.handle().available_monitors() {
                let (mut w, mut h) = (0u32, 0u32);
                for m in mons {
                    let f = m.scale_factor().max(1.0);
                    w = w.max((m.size().width as f64 / f).ceil() as u32);
                    h = h.max((m.size().height as f64 / f).ceil() as u32);
                }
                yorvm_core::qemu::set_host_screen(w, h);
            }
            restore_window(app.handle());
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" && matches!(event, tauri::WindowEvent::Resized(_)) {
                save_window(window);
            }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() != "main" {
                    return;
                }
                let s = window.state::<AppState>();
                s.reap();
                let any = s.vm_count() > 0;
                if any && !s.quitting.load(std::sync::atomic::Ordering::SeqCst) {
                    api.prevent_close();
                    let _ = window.emit("close-requested", ());
                }
            }
        })
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            host_info, list_templates, list_vms, create_vm, start_vm, stop_vm,
            pause_vm, reset_vm, log_path, send_ctrl_alt_del, list_snapshots, snapshot, delete_vm,
            get_vm, update_vm, clone_vm, inspect_import, import_vm, drop_files, test_start_vm, apply_recipe, export_vm, check_disk,
            detect_installer, list_regions, snapshot_tree, set_encryption,
            list_yornets, create_yornet, update_yornet, delete_yornet, reset_yornets, bridge_info,
            host_usb, usb_live, host_pci, pci_bind_commands, check_update, install_update, host_checks, host_fix, guest_tools_status,
            run_selftest, get_api, set_api, get_gateway, set_gateway, remotes_list, remote_add, remote_remove, remote_call, remote_screen, seamless_state, set_window_region, seamless_cover, seamless_place, set_screen_mode, open_ssh, stop_all, cancel_quit, running_count, quit_app
        ])
        .build(tauri::generate_context!())
        .expect("YorVM could not start");

    // The API only starts if the user turned it on.
    let _ = apply_api(app.handle());
    let _ = apply_gateway(app.handle());

    app.run(|handle, event| {
        // When closing YorVM: force-stop running VMs, so that no
        // onzichtbare QEMU-processen achterblijven.
        if let tauri::RunEvent::Exit = event {
            let s = handle.state::<AppState>();
            // Nooit eindeloos wachten: anders blijft YorVM onzichtbaar draaien en
            // the app no longer opens (a second start only brings the
            // old, invisible process to the front).
            let vms: Vec<_> = s.running.lock().unwrap().drain().collect();
            let held: Vec<_> = {
                let mut pool = s.qmp_pool.lock().unwrap();
                vms.iter().map(|(id, _)| pool.remove(id).and_then(|slot| slot.conn)).collect()
            };
            for ((_, mut vm), conn) in vms.into_iter().zip(held) {
                // Reuse the fixed connection (QEMU accepts only one client),
                // otherwise try briefly; if that fails, force stop.
                // `quit` is like kill a hard stop; without an open connection
                // kill straight away (a new QMP connection can wait a long time).
                match conn {
                    Some(mut q) => { let _ = q.quit(); }
                    None => { let _ = vm.qemu.kill(); }
                }
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
                while std::time::Instant::now() < deadline && matches!(vm.qemu.try_wait(), Ok(None)) {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                if matches!(vm.qemu.try_wait(), Ok(None)) {
                    let _ = vm.qemu.kill();
                    let _ = vm.qemu.wait();
                }
                vm.alive();
            }
            s.nets.stop_all();
        }
    });
}
