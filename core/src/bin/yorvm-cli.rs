//! Simple CLI on top of yorvm-core. Handy to test the core without a GUI.
//!
//!   yorvm-cli host
//!   yorvm-cli templates
//!   yorvm-cli create <template> <naam> [--iso pad]
//!   yorvm-cli list
//!   yorvm-cli args <id>            (show the QEMU command)
//!   yorvm-cli start <id> [--iso] [--headless]
//!   yorvm-cli snapshot <id> <create|apply|delete|list> [name]
//!   yorvm-cli delete <id>
//!   yorvm-cli nets                 (YorNet networks)
//!   yorvm-cli usb                  (aangesloten USB-apparaten)
//!   yorvm-cli switch               (loose virtual switch; prints the port)
//!   yorvm-cli selftest             (self-test of this computer; report on stdout)
//!
//! Encrypted VMs: password via the environment variable YORVM_PASSWORD
//! (never as an argument: that is visible to other programs).

use yorvm_core::{host::HostInfo, launch, qemu, store::Store, templates, Result};

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |f: &str| args.iter().any(|a| a == f);
    let opt = |f: &str| args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).cloned();
    let pos = |i: usize| args.get(i).cloned().unwrap_or_default();

    let host = HostInfo::detect();
    let loc = qemu::QemuLocator::default();
    let store = match std::env::var("YORVM_HOME") {
        Ok(d) => Store::at(d)?,
        Err(_) => Store::default_location()?,
    };

    match pos(0).as_str() {
        "host" => println!("{}", serde_json::to_string_pretty(&host)?),
        "templates" => {
            for t in templates::all() {
                println!("{:<12} {:<28} {}", t.key, t.label, t.note);
            }
        }
        "create" => {
            let t = templates::find(&pos(1))
                .ok_or_else(|| yorvm_core::Error::Invalid(format!("onbekend template {}", pos(1))))?;
            let mut vm = t.instantiate(&pos(2));
            vm.iso = opt("--iso").map(Into::into);
            let vm = store.create(vm, &loc)?;
            println!("created: {} ({})", vm.name, vm.id);
        }
        "list" => {
            for vm in store.list()? {
                let speed = if host.is_native(vm.arch) { "native" } else { "emulatie" };
                println!("{:<20} {:<24} {:?} {} CPU {} MB [{speed}]", vm.id, vm.name, vm.arch, vm.cpus, vm.memory_mb);
            }
        }
        "args" => {
            let vm = store.get(&pos(1))?;
            let mut opts = qemu::LaunchOptions::simple(4444, qemu::Display::Window(host.default_display().into()));
            opts.boot_from_iso = flag("--iso");
            if vm.uses_uefi()
                && let Some(fw) = loc.uefi(vm.arch, vm.secure_boot) {
                    opts.secure_boot = fw.secure;
                    opts.firmware = Some((fw.code, store.vm_dir(&vm.id).join("efivars.fd")));
                }
            let a = qemu::build_args(&vm, &store.disk_path(&vm.id), &host, &opts);
            println!("{} {}", vm.arch.qemu_binary(), a.join(" "));
        }
        "start" => {
            let vm = store.get(&pos(1))?;
            let mode = if flag("--headless") { launch::DisplayMode::Headless } else { launch::DisplayMode::Window };
            let nets = yorvm_core::yornet::YorNetManager::default();
            let password = std::env::var("YORVM_PASSWORD").ok();
            let ctx = launch::StartContext { password: password.as_deref(), nets: Some(&nets) };
            let mut r = launch::start_with(&store, &loc, &host, &vm, flag("--iso"), mode, ctx)?;
            println!("started: {}", serde_json::to_string_pretty(&r.info)?);
            if r.info.accel_fallback {
                eprintln!("note: no hardware acceleration. {}", launch::accel_help(&host));
            }
            let status = r.qemu.wait()?;
            r.alive();
            println!("VM stopped: {status}");
        }
        "snapshot" => {
            let id = pos(1);
            match pos(2).as_str() {
                "list" => store.list_snapshots(&id, &loc)?.iter().for_each(|s| println!("{s}")),
                action => {
                    let password = std::env::var("YORVM_PASSWORD").ok();
                    store.offline_snapshot_with_password(&id, action, &pos(3), &loc, password.as_deref())?
                }
            }
        }
        "delete" => store.delete(&pos(1))?,
        "switch" => {
            // Loose virtual switch (YorNet without router), e.g. for testing.
            let sw = yorvm_core::yornet::Switch::start()?;
            println!("{}", sw.port());
            loop {
                std::thread::sleep(std::time::Duration::from_secs(3600));
            }
        }
        "nets" => {
            for n in yorvm_core::yornet::YorNetStore::at(store.root()).list()? {
                println!("{:<9} {:<24} {:?} {}/{} gateway {}", n.id, n.name, n.kind, n.subnet, n.prefix, n.gateway());
            }
        }
        "usb" => {
            for d in yorvm_core::devices::usb_devices() {
                println!("{:04x}:{:04x}  {}", d.vendor_id, d.product_id, d.name);
            }
        }
        "selftest" => {
            let host = HostInfo::detect();
            let r = yorvm_core::selftest::run(&loc, &host, env!("CARGO_PKG_VERSION"), &|t| eprintln!("... {t}"));
            print!("{}", r.text());
            if r.failures() > 0 {
                std::process::exit(2);
            }
        }
        _ => println!("usage: yorvm-cli <host|templates|create|list|args|start|snapshot|delete|nets|usb|selftest> ..."),
    }
    Ok(())
}
