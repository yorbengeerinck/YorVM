//! libtpms koppelen. Op Linux/macOS via pkg-config; op Windows (MSYS2) of
//! elders via LIBTPMS_LIB_DIR (map met libtpms.a/.dll.a/.so). Met
//! LIBTPMS_STATIC=1 wordt libtpms statisch meegelinkt.
fn main() {
    println!("cargo:rerun-if-env-changed=LIBTPMS_LIB_DIR");
    if let Ok(dir) = std::env::var("LIBTPMS_LIB_DIR") {
        println!("cargo:rustc-link-search=native={dir}");
    } else if let Ok(out) = std::process::Command::new("pkg-config").args(["--libs-only-L", "libtpms"]).output() {
        for part in String::from_utf8_lossy(&out.stdout).split_whitespace() {
            if let Some(d) = part.strip_prefix("-L") {
                println!("cargo:rustc-link-search=native={d}");
            }
        }
    }
    println!("cargo:rerun-if-env-changed=LIBTPMS_STATIC");
    if std::env::var_os("LIBTPMS_STATIC").is_some() {
        // Windows-build: libtpms zit in het programma, OpenSSL (libcrypto) als DLL.
        println!("cargo:rustc-link-lib=static=tpms");
        println!("cargo:rustc-link-lib=crypto");
        // Windows (MSYS2): regex (libsystre) en clock_gettime (winpthread).
        println!("cargo:rerun-if-env-changed=LIBTPMS_EXTRA_LIBS");
        for lib in std::env::var("LIBTPMS_EXTRA_LIBS").unwrap_or_default().split(',').filter(|l| !l.is_empty()) {
            println!("cargo:rustc-link-lib={lib}");
        }
    } else {
        println!("cargo:rustc-link-lib=tpms");
    }
}
