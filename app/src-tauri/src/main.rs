// Geen extra consolevenster op Windows in release-builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! YorVM desktop-app: een dunne Tauri-schil rond yorvm-core.
//! Elke functie hieronder is een "command" die de UI (ui/app.js) aanroept.

use std::collections::HashMap;
use std::sync::Mutex;

use yorvm_core::launch::{self, DisplayMode, RunningVm, RuntimeInfo};
use yorvm_core::{disk, host::HostInfo, import, qemu, qmp::Qmp, store::Store, templates, vm::VmConfig};
use serde::{Deserialize, Serialize};
use tauri::{Manager, State};

struct AppState {
    host: HostInfo,
    loc: qemu::QemuLocator,
    store: Store,
    running: Mutex<HashMap<String, RunningVm>>,
}

impl AppState {
    /// Ruim VM's op die gestopt zijn (afgesloten vanuit de guest, gecrasht, ...).
    /// Stopte een VM omdat ze herstartte, dan wordt ze meteen opnieuw gestart
    /// als vers QEMU-proces (zonder ISO, dus vanaf de schijf).
    fn reap(&self) {
        let mut restart = Vec::new();
        self.running.lock().unwrap().retain(|id, v| {
            if v.alive() {
                return true;
            }
            if v.wants_restart() {
                restart.push((id.clone(), v.mode));
            }
            false
        });
        for (id, mode) in restart {
            let Ok(vm) = self.store.get(&id) else { continue };
            if let Ok(run) = launch::start(&self.store, &self.loc, &self.host, &vm, false, mode) {
                self.running.lock().unwrap().insert(id, run);
            }
        }
    }

    fn qmp(&self, id: &str) -> Result<Option<Qmp>, String> {
        self.reap();
        let port = self.running.lock().unwrap().get(id).map(|r| r.info.qmp_port);
        match port {
            Some(p) => Qmp::connect(p).map(Some).map_err(err),
            None => Ok(None),
        }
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
fn host_info(s: State<AppState>) -> HostView {
    HostView {
        info: s.host.clone(),
        app_name: yorvm_core::APP_NAME,
        qemu_found: s.loc.img().is_ok(),
        qemu_bundled: s.loc.bundled.is_some(),
        swtpm_found: s.loc.swtpm().is_some(),
        data_dir: s.store.root().display().to_string(),
        accel_help: launch::accel_help(&s.host),
    }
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
    paused: bool,
    native: bool,
    runtime: Option<RuntimeInfo>,
}

#[tauri::command]
fn list_vms(s: State<AppState>) -> Result<Vec<VmView>, String> {
    s.reap();
    let runtimes: HashMap<String, RuntimeInfo> =
        s.running.lock().unwrap().iter().map(|(k, v)| (k.clone(), v.info.clone())).collect();
    Ok(s.store
        .list()
        .map_err(err)?
        .into_iter()
        .map(|c| {
            let rt = runtimes.get(&c.id).cloned();
            let paused = rt
                .as_ref()
                .and_then(|r| Qmp::connect(r.qmp_port).ok())
                .and_then(|mut q| q.status().ok())
                .is_some_and(|st| st == "paused");
            VmView { running: rt.is_some(), paused, native: s.host.is_native(c.arch), runtime: rt, config: c }
        })
        .collect())
}

#[derive(Deserialize)]
struct CreateRequest {
    template: String,
    name: String,
    iso: Option<String>,
    cpus: Option<u32>,
    memory_mb: Option<u32>,
    disk_gb: Option<u32>,
}

#[tauri::command]
fn create_vm(s: State<AppState>, req: CreateRequest) -> Result<VmConfig, String> {
    let t = templates::find(&req.template).ok_or("onbekend template")?;
    let mut vm = t.instantiate(&req.name);
    vm.iso = req.iso.filter(|p| !p.is_empty()).map(Into::into);
    if let Some(v) = req.cpus { vm.cpus = v; }
    if let Some(v) = req.memory_mb { vm.memory_mb = v; }
    if let Some(v) = req.disk_gb { vm.disk_gb = v; }
    s.store.create(vm, &s.loc).map_err(err)
}

/// Start een VM. `window = true` opent een apart QEMU-venster, anders
/// verschijnt het beeld in de app zelf.
#[tauri::command]
async fn start_vm(app: tauri::AppHandle, id: String, boot_iso: bool, window: Option<bool>) -> Result<RuntimeInfo, String> {
    // Opstarten kan even duren (swtpm, terugval naar TCG); niet op de UI-thread.
    tauri::async_runtime::spawn_blocking(move || {
        let s = app.state::<AppState>();
        s.reap();
        if s.running.lock().unwrap().contains_key(&id) {
            return Err("VM draait al".into());
        }
        let vm = s.store.get(&id).map_err(err)?;
        let mode = if window.unwrap_or(false) { DisplayMode::Window } else { DisplayMode::InApp };
        let run = launch::start(&s.store, &s.loc, &s.host, &vm, boot_iso, mode).map_err(err)?;
        let info = run.info.clone();
        s.running.lock().unwrap().insert(id, run);
        Ok(info)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
fn stop_vm(s: State<AppState>, id: String, force: bool) -> Result<(), String> {
    let mut q = s.qmp(&id)?.ok_or("VM draait niet")?;
    if force { q.quit().map_err(err) } else { q.powerdown().map_err(err) }
}

/// Herstart de VM (zoals de resetknop van een pc): QEMU sluit af en YorVM
/// start meteen een vers proces. Werkt ook waar een reset binnen hetzelfde
/// proces faalt (WHPX op Windows).
#[tauri::command]
async fn reset_vm(app: tauri::AppHandle, id: String) -> Result<(), String> {
    blocking(app, move |s| {
        let mut q = s.qmp(&id)?.ok_or("VM draait niet")?;
        q.reset().map_err(err)?;
        // Wachten tot het oude proces weg is, dan meteen herstarten.
        for _ in 0..100 {
            let gone = s.running.lock().unwrap().get_mut(&id).is_none_or(|v| !v.alive());
            if gone {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        s.reap();
        if s.running.lock().unwrap().contains_key(&id) {
            Ok(())
        } else {
            Err("herstarten mislukt; zie qemu.log in de map van de VM".into())
        }
    })
    .await
}

/// Pad naar het QEMU-logbestand van een VM (voor probleemoplossing).
#[tauri::command]
fn log_path(s: State<AppState>, id: String) -> String {
    s.store.vm_dir(&id).join("qemu.log").display().to_string()
}

#[tauri::command]
fn pause_vm(s: State<AppState>, id: String, pause: bool) -> Result<(), String> {
    let mut q = s.qmp(&id)?.ok_or("VM draait niet")?;
    if pause { q.pause().map_err(err) } else { q.resume().map_err(err) }
}

/// Stuur Ctrl+Alt+Del (kan niet via het toetsenbord: het OS vangt die af).
#[tauri::command]
fn send_ctrl_alt_del(s: State<AppState>, id: String) -> Result<(), String> {
    let mut q = s.qmp(&id)?.ok_or("VM draait niet")?;
    q.execute(
        "send-key",
        Some(serde_json::json!({ "keys": [
            {"type": "qcode", "data": "ctrl"}, {"type": "qcode", "data": "alt"}, {"type": "qcode", "data": "delete"}
        ]})),
    )
    .map(|_| ())
    .map_err(err)
}

#[tauri::command]
fn list_snapshots(s: State<AppState>, id: String) -> Result<Vec<String>, String> {
    s.store.list_snapshots(&id, &s.loc).map_err(err)
}

/// Snapshot maken/terugzetten/verwijderen. Live via QMP als de VM draait,
/// anders offline via qemu-img.
#[tauri::command]
fn snapshot(s: State<AppState>, id: String, action: String, name: String) -> Result<(), String> {
    match s.qmp(&id)? {
        Some(mut q) => match action.as_str() {
            "create" => q.save_snapshot(&name).map_err(err),
            "apply" => {
                // Vangnet: eerst de huidige toestand bewaren
                q.save_snapshot(&yorvm_core::store::safety_snapshot_name()).map_err(err)?;
                q.load_snapshot(&name).map_err(err)
            }
            "delete" => {
                yorvm_core::qmp::check_name(&name).map_err(err)?;
                q.hmp(&format!("delvm {name}")).map(|_| ()).map_err(err)
            }
            _ => Err("onbekende actie".into()),
        },
        None if action == "apply" => s.store.apply_snapshot_safely(&id, &name, &s.loc).map(|_| ()).map_err(err),
        None => s.store.offline_snapshot(&id, &action, &name, &s.loc).map_err(err),
    }
}

#[tauri::command]
fn delete_vm(s: State<AppState>, id: String) -> Result<(), String> {
    ensure_stopped(&s, &id)?;
    s.store.delete_and_gc(&id, &s.loc).map_err(err)
}

fn ensure_stopped(s: &AppState, id: &str) -> Result<(), String> {
    s.reap();
    if s.running.lock().unwrap().contains_key(id) {
        return Err("stop de VM eerst".into());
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
fn get_vm(s: State<AppState>, id: String) -> Result<VmConfig, String> {
    s.store.get(&id).map_err(err)
}

#[tauri::command]
async fn update_vm(app: tauri::AppHandle, config: VmConfig) -> Result<VmConfig, String> {
    blocking(app, move |s| {
        ensure_stopped(s, &config.id)?;
        s.store.update(&config, &s.loc).map_err(err)
    })
    .await
}

#[tauri::command]
async fn clone_vm(app: tauri::AppHandle, id: String, name: String, linked: bool) -> Result<VmConfig, String> {
    blocking(app, move |s| {
        ensure_stopped(s, &id)?;
        s.store.clone_vm(&id, &name, linked, &s.loc).map_err(err)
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
        let plan = import::inspect(std::path::Path::new(&path), &scratch).map_err(err);
        let _ = std::fs::remove_dir_all(&scratch);
        plan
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

#[tauri::command]
async fn export_vm(app: tauri::AppHandle, id: String, format: disk::ExportFormat, dest: String) -> Result<(), String> {
    blocking(app, move |s| {
        ensure_stopped(s, &id)?;
        s.store.export_disk(&id, std::path::Path::new(&dest), format, &s.loc).map_err(err)
    })
    .await
}

#[tauri::command]
async fn check_disk(app: tauri::AppHandle, id: String, repair: bool) -> Result<disk::CheckReport, String> {
    blocking(app, move |s| {
        ensure_stopped(s, &id)?;
        disk::check(&s.loc, &s.store.disk_path(&id), repair).map_err(err)
    })
    .await
}

fn main() {
    let state = AppState {
        host: HostInfo::detect(),
        loc: qemu::QemuLocator::default(),
        store: Store::default_location().expect("kan data-map niet aanmaken"),
        running: Mutex::new(HashMap::new()),
    };
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            host_info, list_templates, list_vms, create_vm, start_vm, stop_vm,
            pause_vm, reset_vm, log_path, send_ctrl_alt_del, list_snapshots, snapshot, delete_vm,
            get_vm, update_vm, clone_vm, inspect_import, import_vm, export_vm, check_disk
        ])
        .build(tauri::generate_context!())
        .expect("YorVM kon niet starten");

    app.run(|handle, event| {
        // Bij afsluiten van YorVM: draaiende VM's hard stoppen, zodat er geen
        // onzichtbare QEMU-processen achterblijven.
        if let tauri::RunEvent::Exit = event {
            let s = handle.state::<AppState>();
            for (_, mut vm) in s.running.lock().unwrap().drain() {
                if let Ok(mut q) = Qmp::connect(vm.info.qmp_port) {
                    let _ = q.quit();
                }
                let _ = vm.qemu.wait();
                vm.alive();
            }
        }
    });
}
