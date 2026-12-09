# Image without VNC (phase 3, task 3): research and plan

Status: 13 November 2026. Reason: the measurements in SMOOTH-IMAGE.md. JavaScript
is not the brake (JS under 10%), compression is not either. Via VNC QEMU delivers no more
than about 10 to 16 MB/s. With Sharp we reach about 25 fps on video this way.

## 1. What the bundled QEMU (11.1.3, Windows x64) can do

Checked in the program itself (`-display help`, `-device help` and the texts in
`qemu-system-x86_64.exe`):

| Component | Present | Meaning |
|---|---|---|
| `-display dbus` with `p2p=yes` | yes | image and input via a private D-Bus connection |
| `org.qemu.Display1.Listener.Win32.Map` / `ScanoutMap` / `UpdateMap` | yes | **framebuffer as shared memory on Windows** |
| QMP `get-win32-socket` | yes | the app gets its own socket, without a port |
| `Listener.Win32.D3d11` / `ScanoutTexture2d` | yes, in the code | image as GPU texture; needs a build with ANGLE (EGL), and those DLLs are missing |
| `virtio-vga-gl`, `virtio-gpu-gl`, `libvirglrenderer-1.dll` | yes | 3D for Linux guests; needs an OpenGL display |
| `egl-headless` | yes | needs EGL, which is missing from this Windows build |
| SPICE (`libspice-server-1.dll`, `qxl`) | yes | also a network protocol: same kind of route as VNC |

Conclusion: the **2D route via shared memory works with the QEMU we already bundle.**
No new QEMU build is needed. SPICE falls away: like VNC it is a protocol
for remote desktop, with encoding and sending.

## 2. How the new route works

```
Guest draws into framebuffer
  -> QEMU (display dbus, p2p) reports ScanoutMap(handle, width, height, stride) once
  -> per change UpdateMap(x, y, w, h): only "this rectangle has changed"
  -> YorVM (Rust) reads the pixels directly from the same memory (MapViewOfFile)
  -> pass on to the window (see 3)
```

Nothing is encoded or compressed, and nothing goes over TCP. Per image only a short
message with a rectangle is sent. This is the same principle as with
VMware: the host reads the guest's memory directly.

VNC can keep running alongside D-Bus in the first phase (QEMU allows `-vnc`
next to `-display dbus`), for keyboard, mouse, clipboard and resolution. That way
only one thing changes per step.

## 3. The hardest part: from Rust to the window

The app is a WebView2 window (Tauri). There are two ways to get the pixels into it:

**A. WebView2 SharedBuffer (recommended first).** Rust creates with
`CreateSharedBuffer` a shared memory block that JavaScript sees as an ArrayBuffer,
without a copy through the message channel. Per change Rust copies the changed
rectangle from QEMU's memory into that block. A full image of 1272x715 is
3.6 MB, and copying it takes less than a millisecond. JS gets a short
message and puts the rectangle on the screen with WebGL (`texSubImage2D`).
Advantage: the rest of the interface stays HTML. Disadvantage: only for Windows (Linux and macOS need
something different), and it goes via `with_webview` and `webview2-com`, outside the
normal Tauri API.

**B. Own window on top of the WebView.** Rust draws with Direct3D in its own
window at the position of the screen area. This is the fastest and looks most like
VMware, but notifications and dialogs of the HTML interface then fall behind the
image, and position and size must always match. Only do this if A is not enough.

## 4. Step plan

Each step ends with a measurement. We only continue when the measurement is good.

**Step 0: trial measurement (small, decides everything).** A separate Rust test tool that starts QEMU
with `-display dbus,p2p=yes` next to the existing VNC. Via QMP `get-win32-socket` and
`add_client` it connects, receives `ScanoutMap` and counts `UpdateMap` per second
during the same video.
- If QEMU reaches 50 to 60 updates per second this way: then the brake was in the VNC route and
  the rebuild is worth it.
- If it stays around 25: then the brake sits deeper (tracking changed parts under WHPX,
  or the main loop of QEMU), and another route does not help. Then we stop
  here and have broken nothing.
- Building block: the Rust crate `qemu-display` (from the maker of the D-Bus display), which
  already handles `ScanoutMap` on Windows. Whether that builds and works well on Windows
  has not yet been checked; that is part of step 0.

**Step 1: image via SharedBuffer in the app (medium).** Behind a switch in Preferences
("Image route: VNC / Direct (test)"). Input, clipboard and resolution stay
via VNC. The measurement line gets the same fields (fps, response), so we can
compare VNC and Direct on the same video.

**Step 2: input and resolution via D-Bus (medium).** D-Bus has its own
interfaces for Keyboard, Mouse and passing the window size (`SetUIInfo`)
and Clipboard. After that VNC is only a fallback option. Only once step 1 is proven.

**Step 3: Linux and macOS.** The same design with `Listener.Unix.Map` (shared
memory via an fd). Only the route to the window differs per OS.

## 5. Security (why this is also safer)

- **No port anymore.** VNC now listens on 127.0.0.1 with a password. Any process on
  the PC can try to connect. The D-Bus socket goes via QMP directly to
  YorVM; there is nothing to connect to.
- **QEMU checks the receiver.** For the shared mapping QEMU asks for the PID of
  the other side and duplicates the handle only to that process.
- **Pixels only.** The guest still only delivers a framebuffer, as with
  VNC. No new guest code enters the host, which is the case with 3D (see 6).
- Point of attention: open the mapping read-only in YorVM, and check width, height and stride
  from `ScanoutMap` against the size of the mapping before reading.
  That is input from outside (QEMU, and behind it the guest).

## 6. And 3D, drawing by the GPU instead of the processor?

Honest answer: for a **Windows guest on a Windows host** no usable route exists now.

- **Guest drivers are experimental and only for Linux hosts.** There are
  community drivers for 3D in Windows guests via virtio-gpu (Yttrium viogpu3d,
  vgpu3d, vmlab-win3d). They are all test-signed: test mode is needed and
  Secure Boot must be off. They rely on Venus/virglrenderer with Vulkan and dma-buf on a **Linux**
  host. For Yttrium a DWM crash loop has been reported on Windows 11 24H2.
- **On a Windows host** EGL/ANGLE is missing here, and Venus needs dma-buf, which
  Windows does not have.
- **Hyper-V GPU-P** (GPU partitioning, like Easy-GPU-PV) gives real DirectX in
  a Windows guest. But it only works with Hyper-V VMs, not with QEMU/WHPX, and
  Hyper-V is not included in Windows 11 Home.

What is correct: in your measurement the guest drew 64 fps with the processor (TestUFO in the
VM). So drawing is not the brake now, the transport to the window is. That is why
task 3 comes first. 3D stays on the list for phase 4:
- Linux guests: virgl via `virtio-vga-gl`; first test in "separate window" with
  `-display gtk,gl=on`.
- Windows guests on a Linux host: one of the drivers above, once a signed version exists.
- A separate Hyper-V route for Windows Pro: GPU-P.

## Sources
- QEMU D-Bus display: https://qemu.readthedocs.io/en/master/interop/dbus-display.html
- Shared memory on win32: https://qemu.googlesource.com/qemu/+/48dddba1763b2134e81ae6765b19184fd907f142
- WebView2 SharedBuffer: https://learn.microsoft.com/en-us/dotnet/api/microsoft.web.webview2.core.corewebview2.postsharedbuffertoscript
- vgpu3d: https://github.com/fastchain/vgpu3d
- Yttrium viogpu3d: https://github.com/milesbuckton/yttrium-virtio-gpu
- DWM crash loop: https://github.com/arehnman/yttrium-virtio-gpu/issues/21
- vmlab-win3d: https://github.com/VMLabDev/vmlab-win3d
