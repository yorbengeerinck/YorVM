# Smooth image: measuring and tuning

## The chain
VM screen (virtio-vga) -> QEMU VNC (`-vnc 127.0.0.1:N,websocket=...,lossy=on`) -> noVNC in the app (canvas) -> scale to the screen area.
Everything happens locally, so bandwidth is rarely the problem; CPU and delay between steps are.

## Measuring in the app
Open a running VM and click **Measure** above the screen. A line appears that refreshes every second:

`42 fps · 1.80 MB/s · response 38 ms (p95 70) · 1920x1080 · profile balanced`

- **fps**: how many image updates per second come in (on a still desktop this is low, which is normal).
- **MB/s**: data from QEMU to the app.
- **response**: time between your key press or click and the next new image (median and 95th percentile). This is the perceived delay.
- Click the line to copy the last 60 measurements.

## Image profile
Preferences, "VM screen image profile": Fast (quality 3, compression 0), Balanced (6, 1), Sharp (9, 2). Changes apply at once, without a restart.

## Test procedure (about 5 minutes)
1. Start the VM, click Measure.
2. Per profile (Fast, Balanced, Sharp): drag a window across the desktop for 10 seconds and play a video for 10 seconds (e.g. YouTube in Edge). Note fps and response.
3. Type for 10 seconds in Notepad and note the response.
4. Send the copied measurements. We choose the default based on those.

## Known limitation
Multiple screens and 3D acceleration are not built; they need a different display path (SPICE or virtio-gpu with OpenGL) and are listed as open in FEATURES.md.

## First measurement (12 November 2026, Windows 11, WHPX, 1272x715)
Per profile about 60 seconds of dragging, video and typing (not exactly the same actions):

| Profile | fps (range) | MB/s | response |
|---|---|---|---|
| Balanced | 26 to 62 | 0.02 to 5 | 11 to 30 ms, peaks 90 to 200 ms |
| Fast | 20 to 65 | 0.03 to 10 | 2 to 30 ms, peak 87 ms |
| Sharp | 28 to 66 | 0.03 to 5 | 6 to 29 ms, peak 93 ms |

Conclusion: locally bandwidth is no limit and the profiles differ little. Sharp reached the highest fps without extra data traffic, so Sharp became the default. Fast stays available for slow machines.

## Fixed pace (image rate)
Preferences, "VM screen image rate": Unlimited, 24, 30, 45, 60, 90, 120 or a custom value (1 to 240). The app then asks the VM for a new image exactly that often, so the pace is even instead of peaking and dipping. The measurement line shows "target 30 fps". It can never be faster than the VM itself draws: if the VM reaches 40 fps and you set 60, it stays at 40. If you want a steady 60, the VM must also reach that (see the measurement).

### How the fixed pace works
With a set pace the app itself sends a request for a new image every 1000/fps ms, on a fixed grid that corrects itself. Images that arrive in a burst after a stutter are drawn at the pace. That way you are neither below nor above the target. Limitation: if the VM has no new image (still desktop) or freezes for a while, there is nothing to draw; then you see 0 fps until there is movement again.

### Measurement with YouTube at 30 fps (20:30, Sharp)
Average 28.6 fps (range 24 to 34), response 11 to 33 ms. Slightly under the target because a new video image was sometimes ready just after the request moment. Adjustment: requests go at double the rate and drawing happens on the grid of the target, so there is a fresh image ready at every draw moment.

### Measurement 20:38 (pace grid with setTimeout): worse
Average about 22 fps instead of 30. Cause: on Windows setTimeout ticks in steps of about 15 ms, so a clock of 16.7 ms went out of step. The clock is now requestAnimationFrame (in sync with the screen).

## Raw profile: is compression the brake? (13 November 2026)

Suspicion: in the VM TestUFO reaches 64 fps, in the app about 26 arrive, and with heavy images (4 MB/s) it drops to 7. The loss is therefore between QEMU and the canvas.
The **Raw** profile makes the app offer only the Raw encoding: QEMU does not compress
and noVNC unpacks nothing. The rest (cursor, pace, scale) stays the same, so
compression is the only variable.

Test: same actions as above (dragging, YouTube, Notepad, TestUFO), first
with Sharp, then with Raw, both with image rate Unlimited. Note fps, MB/s, response.
- Raw clearly faster: compression is the brake; Raw (or Fast without zlib) becomes the default.
- Raw equal or slower: the brake sits in the protocol (request-and-answer per image) or in
  JavaScript. Watch MB/s: a full 1920x1080 image raw is over 8 MB, so 30 fps needs
  up to 250 MB/s through the websocket. Then task 3 (display outside VNC) is the real solution.

### Measurement Raw (13 November 2026, 11:12 Belgian time, target 30, 1272x715)
- Light image: 19 to 30 fps at 0.1 MB/s, as with the compressed profiles.
- Heavy image (video, about 25 s in a row): 10 to 13 fps at 10 to 14 MB/s,
  so about 1 MB per image. With Sharp it was earlier 7 fps at 4 MB/s (not exactly
  the same image, so a hint, not proof).

Conclusion: without compression slightly better (11 against 7), but far from 30. The ceiling
lies around 10 to 14 MB/s. On one PC a websocket can handle hundreds of MB/s,
so compression is not the main brake: it sits in the VNC route itself (QEMU's VNC side or
JavaScript). Raw does not become the default until a comparison on the same image.

To separate the two, the measurement line now shows **JS %**: the part of each second
that noVNC spends on parsing, decoding and drawing. The times in the measurement log are now
in Belgian time (previously UTC).
- JS close to 100%: JavaScript is the brake (solution: decoding in a worker or task 3).
- JS low (e.g. below 40%) while fps stays low: the app is waiting for QEMU, so the
  brake is in QEMU's VNC server; then task 3 (image outside VNC) is the only way.

### Measurement with JS % (13 November 2026, 11:21 to 11:23, same video, target 30)
In the middle of the same video switched from Raw to Sharp (11:22:28):

| Profile | fps | MB/s | per image | JS |
|---|---|---|---|---|
| Raw | 8 to 14 (avg. about 11) | 8 to 16 | about 1 MB | 3 to 7% |
| Sharp | 17 to 34 (avg. about 25) | 1.5 to 3 | about 85 kB | 3 to 9% |

Conclusions:
1. **JavaScript is not the brake**: JS stays under 10%, even at 16 MB/s. The app is
   mostly waiting.
2. **Compression is not the brake either, but it helps**: on the same image Sharp reaches
   more than double the fps of Raw. What counts is the number of bytes per image, not the
   computation needed to compress them.
3. **The brake is on QEMU's side**, with a ceiling of about 10 to 16 MB/s. Exactly where
   (the VNC thread, QEMU's websocket layer, copying the framebuffer under WHPX) is not yet proven.

Decision: the Raw profile has been removed again, Sharp stays the default. The JS % measurement
stays. Real gains above this level require task 3: the image outside VNC.

## Our own request clock slowed the VM

Measurement with the timer fix active: Unlimited gave on average about 45 fps, but with target 30 or 60 it stayed at about 22 fps. Our own request clock (separate from the answers) turned out to slow QEMU's VNC side. Now the app leaves the request rhythm to noVNC (the next request right after each image) and only puts the DRAWING on a fixed grid via requestAnimationFrame. Expectation: target 30 gives a stable 30, target 60 gives the maximum the VM delivers.

## Measurement inside QEMU: the clock of the VNC server (2026-11-13)

Measured with extra QEMU arguments (`-msg timestamp=on`, `-D <logfile>`, `-trace virtio_gpu_cmd_res_flush`, `-trace vnc_job_nrects`, `-trace console_refresh`), about 90 seconds of video and TestUFO, profile Sharp, Unlimited.

| | per second | rhythm |
|---|---|---|
| Guest offers images (res_flush) | average 38, peaks to 55 | every 15 or 30 ms |
| VNC server sends (vnc_job) | average 27, never more than 33 | every 30 ms, with gaps |

Causes in `ui/vnc.c` of QEMU:

1. The VNC server checks every 30 ms (VNC_REFRESH_INTERVAL_BASE): hard ceiling of 33 fps.
2. After a tick without an image or without an open request from the client it waits 80 ms, then 40, then 30 again. Such a gap of over 100 ms occurred 88 times, about once per second.

In addition the guest itself offers only 38 images on average (TestUFO counts 64 in the guest). The cause of that has not yet been investigated.

Solution in test: `patches/qemu/0004-vnc-refresh-option.patch`: new option `refresh=N` (ms) for `-vnc`, no fixed number, so any pace is possible. With the option the server goes back to N right after an image and slowly backs off when idle. YorVM passes `refresh=4` on Windows if it recognises our own QEMU build (`yorvm-tpm` next to QEMU); a QEMU without the patch refuses the option. `YORVM_VNC_REFRESH=N` forces a value, `0` turns the option off. Linux and macOS use the system QEMU and for now keep the 30 ms clock.

Result (same day, same VM, TestUFO):

| | before the patch | after the patch |
|---|---|---|
| Unlimited, in the app | average 26 fps | average just over 60 fps |
| VNC against the guest's offer | 27 against 38 per second | equal, second by second |
| Target 30, in the app | average 27 | average 29.4 (26 to 32) |

The drawing grid in the app now takes the screen moment closest to the target (slack of half a screen image instead of 1 ms). What remains: during the measurement at target 30 the guest offered only 27 to 43 images per second to QEMU, often with more than 40 ms between two images, while TestUFO counts 64 in the guest. The cause of that has not been investigated. Still to explain: an earlier measurement in the app gave an average of 45 fps on Unlimited, more than these 33.

## Measurement counted some images twice (2026-11-13)

The meter counted every call to `flip`. If there was still work in the noVNC queue (a JPEG still being unpacked), the same flip came past a second time later. As a result the meter showed 35 fps at target 30 and up to 89 fps on Unlimited, more than the 64 the guest can offer. The meter now counts only the flip that really draws. All earlier fps figures from the app may therefore be too high; the figures from the QEMU log (guest offer, VNC output) were not affected by this.

## Where the last brake sits: Windows in the VM (2026-11-13)

After the patch on the VNC server and the improved meter the ceiling is around 37 images per second, for every program. What was measured:

| Test | Outcome | Conclusion |
|---|---|---|
| QEMU log (res_flush against VNC) | VNC follows the guest one to one | QEMU, VNC and app lose nothing |
| Source code of viogpudo (VirtIO GPU DOD) | every image: copy of the changed rectangles, two commands, does not wait | the driver itself is not slow |
| Task Manager in the VM during TestUFO | whole VM 3%, DWM 1.5%, Edge 0.4% | the processor is not the brake |
| 4 busy loops at the lowest priority (keeping vCPUs awake) | still around 35 | waking the vCPUs is not the brake |
| PresentMon | writes nothing (probably no events without a real graphics card) | not usable in this VM |
| Own test window (WinForms, 7000 draws/s) | around 35, like Edge | Windows drops images for every program, not only Edge |
| Registry value `UsePresentProgress=1` of viogpudo, after restart | test window around 51, TestUFO unchanged around 37 | no gain on real content; not included in the guest script |

Conclusion: in this VM Windows composes the desktop with a simulated refresh of 64 Hz, but delivers only about 37 images per second to the display-only driver. The precise reason within Windows has not been found. A real solution needs a different display driver in the guest (a WDDM driver with its own refresh, e.g. the experimental 3D drivers), see docs/IMAGE-WITHOUT-VNC.md. Target 30 is stable.
