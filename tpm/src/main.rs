//! yorvm-tpm: software-TPM 2.0 voor VM's op Windows-hosts.
//!
//! Op Linux en macOS gebruikt YorVM **swtpm**. Dat bestaat niet voor Windows,
//! en QEMU kon daar tot nu toe helemaal geen TPM gebruiken. YorVM bouwt QEMU
//! voor Windows daarom met een kleine patch (`patches/qemu/`) die het
//! TPM-commandokanaal over een gewone socket laat lopen (`data-addr=`), en
//! levert dit programma als TPM erbij.
//!
//! Het TPM zelf is **libtpms** (dezelfde kern als in swtpm). Dit programma
//! spreekt het controleprotocol van swtpm (`tpm_ioctl.h`, big-endian) op een
//! controlekanaal, en voert TPM-commando's uit op een datakanaal.
//!
//! Gebruik:
//!   yorvm-tpm --state DIR [--ctrl tcp:127.0.0.1:0] [--server tcp:127.0.0.1:0]
//!   yorvm-tpm --state DIR --ctrl unix:/pad/ctrl.sock   (POSIX: data via CMD_SET_DATAFD)
//!
//! Bij de start schrijft het één regel op stdout:
//!   YORVM-TPM ctrl=<poort> data=<poort>
//! Elk kanaal neemt precies één verbinding aan (van QEMU) en sluit daarna
//! de luisterpoort. Het programma stopt zodra QEMU het controlekanaal sluit
//! of CMD_SHUTDOWN stuurt.

use std::ffi::{CStr, c_char, c_int, c_uchar};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

type TpmResult = u32;

// --- libtpms -----------------------------------------------------------------

#[repr(C)]
struct Callbacks {
    size_of_struct: c_int,
    nvram_init: Option<extern "C" fn() -> TpmResult>,
    nvram_loaddata: Option<extern "C" fn(*mut *mut c_uchar, *mut u32, u32, *const c_char) -> TpmResult>,
    nvram_storedata: Option<extern "C" fn(*const c_uchar, u32, u32, *const c_char) -> TpmResult>,
    nvram_deletename: Option<extern "C" fn(u32, *const c_char, c_uchar) -> TpmResult>,
    io_init: Option<extern "C" fn() -> TpmResult>,
    io_getlocality: Option<extern "C" fn(*mut u32, u32) -> TpmResult>,
    io_getphysicalpresence: Option<extern "C" fn(*mut c_uchar, u32) -> TpmResult>,
}

unsafe extern "C" {
    fn TPMLIB_GetVersion() -> u32;
    fn TPMLIB_ChooseTPMVersion(ver: c_int) -> TpmResult;
    fn TPMLIB_RegisterCallbacks(cb: *mut Callbacks) -> TpmResult;
    fn TPMLIB_MainInit() -> TpmResult;
    fn TPMLIB_Terminate();
    fn TPMLIB_Process(resp: *mut *mut c_uchar, resp_size: *mut u32, respbufsize: *mut u32, cmd: *mut c_uchar, cmd_size: u32) -> TpmResult;
    fn TPMLIB_VolatileAll_Store(buf: *mut *mut c_uchar, len: *mut u32) -> TpmResult;
    fn TPMLIB_CancelCommand() -> TpmResult;
    fn TPMLIB_SetBufferSize(wanted: u32, min: *mut u32, max: *mut u32) -> u32;
    fn TPMLIB_SetState(st: c_int, buf: *const c_uchar, len: u32) -> TpmResult;
    fn TPMLIB_GetState(st: c_int, buf: *mut *mut c_uchar, len: *mut u32) -> TpmResult;
    fn TPM_IO_TpmEstablished_Get(est: *mut c_uchar) -> TpmResult;
    fn TPM_IO_TpmEstablished_Reset() -> TpmResult;
    fn TPM_Malloc(buf: *mut *mut c_uchar, size: u32) -> TpmResult;
    fn TPM_Free(buf: *mut c_uchar);
}

const TPMLIB_TPM_VERSION_2: c_int = 1;
const TPM_SUCCESS: TpmResult = 0;
const TPM_BAD_PARAMETER: TpmResult = 3;
const TPM_FAIL: TpmResult = 9;
const TPM_BAD_ORDINAL: TpmResult = 10;
const TPM_INVALID_POSTINIT: TpmResult = 38;
const TPM_BAD_LOCALITY: TpmResult = 61;
const TPM_RETRY: TpmResult = 0x800;
/// TPM 2.0: TPM_RC_FAILURE
const TPM_RC_FAILURE: u32 = 0x101;

// --- Controleprotocol (tpm_ioctl.h) ------------------------------------------

const CMD_GET_CAPABILITY: u32 = 1;
const CMD_INIT: u32 = 2;
const CMD_SHUTDOWN: u32 = 3;
const CMD_GET_TPMESTABLISHED: u32 = 4;
const CMD_SET_LOCALITY: u32 = 5;
const CMD_CANCEL_TPM_CMD: u32 = 9;
const CMD_STORE_VOLATILE: u32 = 10;
const CMD_RESET_TPMESTABLISHED: u32 = 11;
const CMD_GET_STATEBLOB: u32 = 12;
const CMD_SET_STATEBLOB: u32 = 13;
const CMD_STOP: u32 = 14;
const CMD_GET_CONFIG: u32 = 15;
const CMD_SET_DATAFD: u32 = 16;
const CMD_SET_BUFFERSIZE: u32 = 17;
const CMD_LOCK_STORAGE: u32 = 19;

const PTM_CAP_INIT: u32 = 1;
const PTM_CAP_SHUTDOWN: u32 = 1 << 1;
const PTM_CAP_GET_TPMESTABLISHED: u32 = 1 << 2;
const PTM_CAP_SET_LOCALITY: u32 = 1 << 3;
const PTM_CAP_CANCEL_TPM_CMD: u32 = 1 << 5;
const PTM_CAP_STORE_VOLATILE: u32 = 1 << 6;
const PTM_CAP_RESET_TPMESTABLISHED: u32 = 1 << 7;
const PTM_CAP_GET_STATEBLOB: u32 = 1 << 8;
const PTM_CAP_SET_STATEBLOB: u32 = 1 << 9;
const PTM_CAP_STOP: u32 = 1 << 10;
const PTM_CAP_GET_CONFIG: u32 = 1 << 11;
const PTM_CAP_SET_DATAFD: u32 = 1 << 12;
const PTM_CAP_SET_BUFFERSIZE: u32 = 1 << 13;
const PTM_CAP_LOCK_STORAGE: u32 = 1 << 16;

const PTM_INIT_FLAG_DELETE_VOLATILE: u32 = 1;

// --- Toestand ----------------------------------------------------------------

/// libtpms is niet thread-safe: alle aanroepen (behalve annuleren) hieronder.
static TPM: Mutex<()> = Mutex::new(());
static RUNNING: AtomicBool = AtomicBool::new(false);
static LOCALITY: AtomicU32 = AtomicU32::new(0);
static STATE_DIR: OnceLock<PathBuf> = OnceLock::new();
static DEBUG: AtomicBool = AtomicBool::new(false);

fn debug(msg: impl FnOnce() -> String) {
    if DEBUG.load(Ordering::Relaxed) {
        eprintln!("yorvm-tpm: {}", msg());
    }
}

/// Bestand voor een NVRAM-blob ("permall", "volatilestate", "savestate").
fn blob_path(name: &str) -> Option<PathBuf> {
    let safe: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    if safe.is_empty() {
        return None;
    }
    Some(STATE_DIR.get()?.join(format!("tpm2-{safe}.bin")))
}

/// Atomisch schrijven: eerst een tijdelijk bestand, dan hernoemen.
fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

extern "C" fn cb_nvram_init() -> TpmResult {
    TPM_SUCCESS
}

extern "C" fn cb_loaddata(data: *mut *mut c_uchar, length: *mut u32, _n: u32, name: *const c_char) -> TpmResult {
    let name = unsafe { CStr::from_ptr(name) }.to_string_lossy().into_owned();
    let Some(p) = blob_path(&name) else { return TPM_FAIL };
    match std::fs::read(&p) {
        Ok(bytes) => {
            let mut buf: *mut c_uchar = std::ptr::null_mut();
            if unsafe { TPM_Malloc(&mut buf, bytes.len().max(1) as u32) } != TPM_SUCCESS {
                return TPM_FAIL;
            }
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf, bytes.len());
                *data = buf;
                *length = bytes.len() as u32;
            }
            debug(|| format!("geladen {name} ({} bytes)", bytes.len()));
            TPM_SUCCESS
        }
        // libtpms verwacht TPM_RETRY als er (nog) niets bewaard is.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => TPM_RETRY,
        Err(_) => TPM_FAIL,
    }
}

extern "C" fn cb_storedata(data: *const c_uchar, length: u32, _n: u32, name: *const c_char) -> TpmResult {
    let name = unsafe { CStr::from_ptr(name) }.to_string_lossy().into_owned();
    let Some(p) = blob_path(&name) else { return TPM_FAIL };
    let bytes = unsafe { std::slice::from_raw_parts(data, length as usize) };
    debug(|| format!("bewaard {name} ({length} bytes)"));
    match write_atomic(&p, bytes) {
        Ok(()) => TPM_SUCCESS,
        Err(_) => TPM_FAIL,
    }
}

extern "C" fn cb_deletename(_n: u32, name: *const c_char, must_exist: c_uchar) -> TpmResult {
    let name = unsafe { CStr::from_ptr(name) }.to_string_lossy().into_owned();
    let Some(p) = blob_path(&name) else { return TPM_FAIL };
    match std::fs::remove_file(&p) {
        Ok(()) => TPM_SUCCESS,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && must_exist == 0 => TPM_SUCCESS,
        Err(_) => TPM_FAIL,
    }
}

extern "C" fn cb_io_init() -> TpmResult {
    TPM_SUCCESS
}

extern "C" fn cb_getlocality(loc: *mut u32, _n: u32) -> TpmResult {
    unsafe { *loc = LOCALITY.load(Ordering::SeqCst) };
    TPM_SUCCESS
}

extern "C" fn cb_physicalpresence(pp: *mut c_uchar, _n: u32) -> TpmResult {
    unsafe { *pp = 0 };
    TPM_SUCCESS
}

fn setup_libtpms() -> Result<(), String> {
    let mut cb = Callbacks {
        size_of_struct: std::mem::size_of::<Callbacks>() as c_int,
        nvram_init: Some(cb_nvram_init),
        nvram_loaddata: Some(cb_loaddata),
        nvram_storedata: Some(cb_storedata),
        nvram_deletename: Some(cb_deletename),
        io_init: Some(cb_io_init),
        io_getlocality: Some(cb_getlocality),
        io_getphysicalpresence: Some(cb_physicalpresence),
    };
    let _g = TPM.lock().unwrap();
    let rc = unsafe { TPMLIB_ChooseTPMVersion(TPMLIB_TPM_VERSION_2) };
    if rc != TPM_SUCCESS {
        return Err(format!("libtpms kent geen TPM 2.0 (0x{rc:x})"));
    }
    let rc = unsafe { TPMLIB_RegisterCallbacks(&mut cb) };
    if rc != TPM_SUCCESS {
        return Err(format!("libtpms-callbacks geweigerd (0x{rc:x})"));
    }
    Ok(())
}

/// PTM_BLOB_TYPE (1, 2, 3) naar TPMLIB_StateType (1, 2, 4).
fn state_type(t: u32) -> Option<c_int> {
    match t {
        1 => Some(1),
        2 => Some(2),
        3 => Some(4),
        _ => None,
    }
}

fn terminate() {
    let _g = TPM.lock().unwrap();
    if RUNNING.swap(false, Ordering::SeqCst) {
        unsafe { TPMLIB_Terminate() };
    }
}

// --- Datakanaal --------------------------------------------------------------

/// Foutantwoord van een TPM 2.0 (tag TPM_ST_NO_SESSIONS).
fn failure_response(rc: u32) -> [u8; 10] {
    let mut r = [0u8; 10];
    r[0..2].copy_from_slice(&0x8001u16.to_be_bytes());
    r[2..6].copy_from_slice(&10u32.to_be_bytes());
    r[6..10].copy_from_slice(&rc.to_be_bytes());
    r
}

/// TPM-commando's uitvoeren tot de verbinding sluit.
fn serve_data(mut s: impl Read + Write) {
    let mut resp: *mut c_uchar = std::ptr::null_mut();
    let mut respbufsize: u32 = 0;
    loop {
        let mut h = [0u8; 10];
        if s.read_exact(&mut h).is_err() {
            break;
        }
        let size = u32::from_be_bytes([h[2], h[3], h[4], h[5]]) as usize;
        if !(10..=64 * 1024).contains(&size) {
            let _ = s.write_all(&failure_response(TPM_RC_FAILURE));
            break;
        }
        let mut cmd = vec![0u8; size];
        cmd[..10].copy_from_slice(&h);
        if s.read_exact(&mut cmd[10..]).is_err() {
            break;
        }
        let out: Vec<u8> = {
            let _g = TPM.lock().unwrap();
            if !RUNNING.load(Ordering::SeqCst) {
                failure_response(TPM_RC_FAILURE).to_vec()
            } else {
                let mut resp_size: u32 = 0;
                let rc = unsafe { TPMLIB_Process(&mut resp, &mut resp_size, &mut respbufsize, cmd.as_mut_ptr(), size as u32) };
                if rc != TPM_SUCCESS || resp.is_null() || resp_size < 10 {
                    failure_response(TPM_RC_FAILURE).to_vec()
                } else {
                    unsafe { std::slice::from_raw_parts(resp, resp_size as usize) }.to_vec()
                }
            }
        };
        debug(|| {
            format!(
                "commando 0x{:08x} -> rc 0x{:08x}",
                u32::from_be_bytes([h[6], h[7], h[8], h[9]]),
                u32::from_be_bytes([out[6], out[7], out[8], out[9]])
            )
        });
        if s.write_all(&out).is_err() {
            break;
        }
    }
    if !resp.is_null() {
        unsafe { TPM_Free(resp) };
    }
}

// --- Controlekanaal ----------------------------------------------------------

/// Lezer van het controlekanaal. Op POSIX kan er bij CMD_SET_DATAFD een
/// bestandsdescriptor meekomen.
trait Ctrl: Read + Write {
    /// Lees de 4 bytes van het commando (met eventueel een fd).
    fn read_cmd(&mut self) -> std::io::Result<(u32, Option<i32>)> {
        let mut b = [0u8; 4];
        self.read_exact(&mut b)?;
        Ok((u32::from_be_bytes(b), None))
    }
    fn passes_fds(&self) -> bool {
        false
    }
}

impl Ctrl for TcpStream {}

#[cfg(unix)]
struct UnixCtrl(std::os::unix::net::UnixStream);

#[cfg(unix)]
impl Read for UnixCtrl {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(b)
    }
}

#[cfg(unix)]
impl Write for UnixCtrl {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.write(b)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

#[cfg(unix)]
impl Ctrl for UnixCtrl {
    fn read_cmd(&mut self) -> std::io::Result<(u32, Option<i32>)> {
        use std::os::fd::AsRawFd;
        let mut b = [0u8; 4];
        let mut got = 0usize;
        let mut fd = None;
        while got < 4 {
            let mut iov = libc::iovec { iov_base: b[got..].as_mut_ptr().cast(), iov_len: 4 - got };
            let mut cbuf = [0u64; 8];
            let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
            msg.msg_iov = &mut iov;
            msg.msg_iovlen = 1;
            msg.msg_control = cbuf.as_mut_ptr().cast();
            msg.msg_controllen = std::mem::size_of_val(&cbuf) as _;
            let n = unsafe { libc::recvmsg(self.0.as_raw_fd(), &mut msg, 0) };
            if n < 0 {
                let e = std::io::Error::last_os_error();
                if e.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(e);
            }
            if n == 0 {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            unsafe {
                let mut c = libc::CMSG_FIRSTHDR(&msg);
                while !c.is_null() {
                    if (*c).cmsg_level == libc::SOL_SOCKET && (*c).cmsg_type == libc::SCM_RIGHTS {
                        let p = libc::CMSG_DATA(c) as *const i32;
                        fd = Some(std::ptr::read_unaligned(p));
                    }
                    c = libc::CMSG_NXTHDR(&msg, c);
                }
            }
            got += n as usize;
        }
        Ok((u32::from_be_bytes(b), fd))
    }
    fn passes_fds(&self) -> bool {
        true
    }
}

fn be(x: u32) -> [u8; 4] {
    x.to_be_bytes()
}

fn read_n(c: &mut impl Read, n: usize) -> std::io::Result<Vec<u8>> {
    let mut v = vec![0u8; n];
    c.read_exact(&mut v)?;
    Ok(v)
}

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

/// Het controlekanaal bedienen. Geeft terug als QEMU klaar is.
fn serve_ctrl(c: &mut impl Ctrl) -> std::io::Result<()> {
    loop {
        let (cmd, fd) = c.read_cmd()?;
        debug(|| format!("ctrl {cmd}"));
        match cmd {
            CMD_GET_CAPABILITY => {
                let mut caps = PTM_CAP_INIT
                    | PTM_CAP_SHUTDOWN
                    | PTM_CAP_GET_TPMESTABLISHED
                    | PTM_CAP_SET_LOCALITY
                    | PTM_CAP_CANCEL_TPM_CMD
                    | PTM_CAP_STORE_VOLATILE
                    | PTM_CAP_RESET_TPMESTABLISHED
                    | PTM_CAP_GET_STATEBLOB
                    | PTM_CAP_SET_STATEBLOB
                    | PTM_CAP_STOP
                    | PTM_CAP_GET_CONFIG
                    | PTM_CAP_SET_BUFFERSIZE
                    | PTM_CAP_LOCK_STORAGE;
                if c.passes_fds() {
                    caps |= PTM_CAP_SET_DATAFD;
                }
                c.write_all(&[be(TPM_SUCCESS), be(caps)].concat())?;
            }
            CMD_INIT => {
                let flags = u32_at(&read_n(c, 4)?, 0);
                terminate();
                let rc = {
                    let _g = TPM.lock().unwrap();
                    let rc = unsafe { TPMLIB_MainInit() };
                    if rc == TPM_SUCCESS {
                        RUNNING.store(true, Ordering::SeqCst);
                        if flags & PTM_INIT_FLAG_DELETE_VOLATILE != 0
                            && let Some(p) = blob_path("volatilestate")
                        {
                            let _ = std::fs::remove_file(p);
                        }
                    }
                    rc
                };
                debug(|| format!("init -> 0x{rc:x}"));
                c.write_all(&be(rc))?;
            }
            CMD_SHUTDOWN => {
                terminate();
                c.write_all(&be(TPM_SUCCESS))?;
                return Ok(());
            }
            CMD_STOP => {
                terminate();
                c.write_all(&be(TPM_SUCCESS))?;
            }
            CMD_GET_TPMESTABLISHED => {
                let mut bit: c_uchar = 0;
                let rc = {
                    let _g = TPM.lock().unwrap();
                    unsafe { TPM_IO_TpmEstablished_Get(&mut bit) }
                };
                let mut r = [0u8; 8];
                r[0..4].copy_from_slice(&be(rc));
                r[4] = bit;
                c.write_all(&r)?;
            }
            CMD_SET_LOCALITY => {
                let loc = read_n(c, 4)?[0] as u32;
                let rc = if loc > 4 {
                    TPM_BAD_LOCALITY
                } else {
                    LOCALITY.store(loc, Ordering::SeqCst);
                    TPM_SUCCESS
                };
                c.write_all(&be(rc))?;
            }
            CMD_RESET_TPMESTABLISHED => {
                let loc = read_n(c, 4)?[0] as u32;
                let rc = if loc > 4 {
                    TPM_BAD_LOCALITY
                } else {
                    let _g = TPM.lock().unwrap();
                    let old = LOCALITY.swap(loc, Ordering::SeqCst);
                    let rc = unsafe { TPM_IO_TpmEstablished_Reset() };
                    LOCALITY.store(old, Ordering::SeqCst);
                    rc
                };
                c.write_all(&be(rc))?;
            }
            CMD_CANCEL_TPM_CMD => {
                // Bewust zonder slot: annuleert een lopend commando.
                let rc = unsafe { TPMLIB_CancelCommand() };
                c.write_all(&be(rc))?;
            }
            CMD_STORE_VOLATILE => {
                let rc = {
                    let _g = TPM.lock().unwrap();
                    if !RUNNING.load(Ordering::SeqCst) {
                        TPM_INVALID_POSTINIT
                    } else {
                        let mut buf: *mut c_uchar = std::ptr::null_mut();
                        let mut len = 0u32;
                        let rc = unsafe { TPMLIB_VolatileAll_Store(&mut buf, &mut len) };
                        let rc = if rc == TPM_SUCCESS && !buf.is_null() {
                            let bytes = unsafe { std::slice::from_raw_parts(buf, len as usize) };
                            match blob_path("volatilestate").map(|p| write_atomic(&p, bytes)) {
                                Some(Ok(())) => TPM_SUCCESS,
                                _ => TPM_FAIL,
                            }
                        } else {
                            rc
                        };
                        if !buf.is_null() {
                            unsafe { TPM_Free(buf) };
                        }
                        rc
                    }
                };
                c.write_all(&be(rc))?;
            }
            CMD_GET_STATEBLOB => {
                let req = read_n(c, 12)?;
                let (ty, offset) = (u32_at(&req, 4), u32_at(&req, 8));
                let mut data = Vec::new();
                let rc = match state_type(ty) {
                    None => TPM_BAD_PARAMETER,
                    Some(st) => {
                        let _g = TPM.lock().unwrap();
                        let mut buf: *mut c_uchar = std::ptr::null_mut();
                        let mut len = 0u32;
                        let rc = unsafe { TPMLIB_GetState(st, &mut buf, &mut len) };
                        if rc == TPM_SUCCESS && !buf.is_null() {
                            let all = unsafe { std::slice::from_raw_parts(buf, len as usize) };
                            data = all.get(offset as usize..).unwrap_or_default().to_vec();
                        }
                        if !buf.is_null() {
                            unsafe { TPM_Free(buf) };
                        }
                        rc
                    }
                };
                // Kop: resultaat, vlaggen, totale lengte, lengte; dan de data.
                let n = data.len() as u32;
                c.write_all(&[be(rc), be(0), be(n), be(n)].concat())?;
                c.write_all(&data)?;
            }
            CMD_SET_STATEBLOB => {
                let req = read_n(c, 12)?;
                let (ty, len) = (u32_at(&req, 4), u32_at(&req, 8));
                if len > 16 * 1024 * 1024 {
                    c.write_all(&be(TPM_BAD_PARAMETER))?;
                    return Ok(());
                }
                let body = read_n(c, len as usize)?;
                let rc = match state_type(ty) {
                    None => TPM_BAD_PARAMETER,
                    Some(st) => {
                        terminate();
                        let _g = TPM.lock().unwrap();
                        unsafe { TPMLIB_SetState(st, body.as_ptr(), body.len() as u32) }
                    }
                };
                c.write_all(&be(rc))?;
            }
            CMD_GET_CONFIG => {
                c.write_all(&[be(TPM_SUCCESS), be(0)].concat())?;
            }
            CMD_SET_BUFFERSIZE => {
                let wanted = u32_at(&read_n(c, 4)?, 0);
                if wanted != 0 && RUNNING.load(Ordering::SeqCst) {
                    c.write_all(&be(TPM_INVALID_POSTINIT))?;
                } else {
                    let (mut min, mut max) = (0u32, 0u32);
                    let used = {
                        let _g = TPM.lock().unwrap();
                        unsafe { TPMLIB_SetBufferSize(wanted, &mut min, &mut max) }
                    };
                    c.write_all(&[be(TPM_SUCCESS), be(used), be(min), be(max)].concat())?;
                }
            }
            CMD_LOCK_STORAGE => {
                let _ = read_n(c, 4)?;
                c.write_all(&be(TPM_SUCCESS))?;
            }
            CMD_SET_DATAFD => {
                #[cfg(unix)]
                if let Some(fd) = fd {
                    use std::os::fd::FromRawFd;
                    let s = unsafe { std::os::unix::net::UnixStream::from_raw_fd(fd) };
                    std::thread::spawn(move || serve_data(s));
                    c.write_all(&be(TPM_SUCCESS))?;
                    continue;
                }
                let _ = fd;
                c.write_all(&be(TPM_FAIL))?;
            }
            _ => {
                c.write_all(&be(TPM_BAD_ORDINAL))?;
            }
        }
    }
}

// --- Start -------------------------------------------------------------------

struct Args {
    state: PathBuf,
    ctrl: String,
    server: Option<String>,
}

fn parse_args() -> Result<Args, String> {
    let mut state = None;
    let mut ctrl = "tcp:127.0.0.1:0".to_string();
    let mut server = None;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--state" => state = it.next().map(PathBuf::from),
            "--ctrl" => ctrl = it.next().ok_or("--ctrl zonder waarde")?,
            "--server" => server = it.next(),
            "--version" => {
                let v = unsafe { TPMLIB_GetVersion() };
                println!("yorvm-tpm {} (libtpms {}.{}.{})", env!("CARGO_PKG_VERSION"), v >> 16, (v >> 8) & 0xff, v & 0xff);
                std::process::exit(0);
            }
            "--debug" => DEBUG.store(true, Ordering::Relaxed),
            other => return Err(format!("onbekende optie {other}")),
        }
    }
    let state = state.ok_or("--state ontbreekt")?;
    if ctrl.starts_with("tcp:") && server.is_none() {
        server = Some("tcp:127.0.0.1:0".into());
    }
    Ok(Args { state, ctrl, server })
}

fn tcp_listen(spec: &str) -> Result<TcpListener, String> {
    let addr = spec.strip_prefix("tcp:").ok_or_else(|| format!("alleen tcp:HOST:POORT: {spec}"))?;
    // Alleen lokaal: een TPM hoort niet op het netwerk.
    if !(addr.starts_with("127.") || addr.starts_with("[::1]") || addr.starts_with("localhost:")) {
        return Err(format!("alleen lokale adressen toegestaan: {addr}"));
    }
    TcpListener::bind(addr).map_err(|e| format!("kan {addr} niet openen: {e}"))
}

fn run() -> Result<(), String> {
    if std::env::var_os("YORVM_DEBUG").is_some() {
        DEBUG.store(true, Ordering::Relaxed);
    }
    let args = parse_args()?;
    std::fs::create_dir_all(&args.state).map_err(|e| format!("statusmap: {e}"))?;
    STATE_DIR.set(args.state.clone()).ok();
    setup_libtpms()?;

    if let Some(path) = args.ctrl.strip_prefix("unix:") {
        #[cfg(unix)]
        {
            let _ = std::fs::remove_file(path);
            let l = std::os::unix::net::UnixListener::bind(path).map_err(|e| format!("{path}: {e}"))?;
            println!("YORVM-TPM ctrl={path}");
            let _ = std::io::stdout().flush();
            let (s, _) = l.accept().map_err(|e| e.to_string())?;
            drop(l);
            let _ = std::fs::remove_file(path);
            let _ = serve_ctrl(&mut UnixCtrl(s));
            terminate();
            return Ok(());
        }
        #[cfg(not(unix))]
        return Err(format!("unix-sockets bestaan hier niet: {path}"));
    }

    let ctrl_l = tcp_listen(&args.ctrl)?;
    let data_l = tcp_listen(args.server.as_deref().unwrap_or("tcp:127.0.0.1:0"))?;
    println!(
        "YORVM-TPM ctrl={} data={}",
        ctrl_l.local_addr().map_err(|e| e.to_string())?.port(),
        data_l.local_addr().map_err(|e| e.to_string())?.port()
    );
    let _ = std::io::stdout().flush();
    // Datakanaal in een eigen draad (QEMU verbindt het tijdens de start).
    std::thread::spawn(move || {
        if let Ok((s, _)) = data_l.accept() {
            drop(data_l);
            let _ = s.set_nodelay(true);
            serve_data(s);
        }
    });
    let (mut s, _) = ctrl_l.accept().map_err(|e| e.to_string())?;
    drop(ctrl_l);
    let _ = s.set_nodelay(true);
    let _ = serve_ctrl(&mut s);
    terminate();
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("yorvm-tpm: {e}");
        std::process::exit(1);
    }
}
