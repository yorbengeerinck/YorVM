// Seamless: a window on your desktop that shows exactly one window of the VM.
// The main window opens, moves and closes these windows; here we only shift
// the visible part of the VM screen along.
import RFB from './vendor/novnc/core/rfb.js';
import { releaseCapture } from './vendor/novnc/core/util/events.js';

// noVNC captures the mouse between press and release with an invisible layer over
// the whole window. If you release the button in another window (e.g. a
// seamless window), that layer stays and no click reaches the VM anymore.
// So release the capture every time the window is left.
window.addEventListener('blur', () => releaseCapture());
document.addEventListener('visibilitychange', () => releaseCapture());
document.addEventListener('mousedown', (e) => { if (e.target?.id === 'noVNC_mouse_capture_elem') releaseCapture(); }, true);

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const params = new URLSearchParams(location.search);
const vmId = params.get('vm');
let want = { x: Number(params.get('x')) || 0, y: Number(params.get('y')) || 0 };
// Title of the window in the VM (taskbar and Alt+Tab), not that of the page.
document.title = params.get('t') || 'VM';
let rfb = null;

// vol=1: this window shows the whole screen of the VM (the shape of the window
// cuts out the windows of the VM); then there is nothing to shift.
const whole = params.get('vol') === '1';
function place() {
  if (whole) return;
  const d = rfb?._display;
  if (!d || !d._viewportLoc) return;
  const dx = want.x - d._viewportLoc.x;
  const dy = want.y - d._viewportLoc.y;
  if (dx || dy) d.viewportChangePos(dx, dy);
}

async function connect() {
  const vms = await invoke('list_vms');
  const vm = vms.find((v) => v.id === vmId);
  const vnc = vm?.running ? vm.runtime?.vnc : null;
  if (!vnc) return;
  rfb = new RFB(document.getElementById('screen'), `ws://127.0.0.1:${vnc.ws_port}`, { credentials: { password: vnc.password } });
  rfb.scaleViewport = false;
  rfb.resizeSession = false;
  rfb.clipViewport = !whole;
  rfb.focusOnClick = true;
  rfb.addEventListener('credentialsrequired', () => rfb.sendCredentials({ password: vnc.password }));
  rfb.addEventListener('connect', () => setTimeout(place, 50));
  // Whole VM (seamless): image top-left and at true size, so every point in
  // this window is exactly the same point in the VM (the window shape is
  // calculated with that). Otherwise noVNC centers a slightly smaller image.
  if (whole) {
    rfb.background = 'transparent';
    const pin = () => { if (rfb._canvas) rfb._canvas.style.margin = '0'; };
    pin();
    rfb.addEventListener('connect', pin);
  }
  // The viewport follows the window size; reposition after a resize.
  new ResizeObserver(() => setTimeout(place, 0)).observe(document.getElementById('screen'));
  setInterval(place, 500);
}

// Title bar of the program (top strip, without the buttons on the right):
// dragging moves this window on your own desktop instead of the program
// in the VM. A normal click (without dragging) still goes to the VM,
// so tabs and menus in the title bar keep working.
// c=1: dialog or menu of a torn-off window; follows the program, no own drag strip.
if (!whole && params.get('c') !== '1') {
  const strip = document.createElement('div');
  strip.style.cssText = 'position:fixed;left:0;top:0;right:150px;height:34px;z-index:10;';
  document.body.append(strip);
  let down = null;
  const toVm = (e, mask) => {
    const loc = rfb?._display?._viewportLoc;
    if (!rfb?._sock || !loc) return;
    try { RFB.messages.pointerEvent(rfb._sock, Math.round(loc.x + e.clientX), Math.round(loc.y + e.clientY), mask); } catch { /* connection gone */ }
  };
  strip.addEventListener('mousedown', (e) => { if (e.button === 0) down = { x: e.clientX, y: e.clientY }; });
  strip.addEventListener('mousemove', (e) => {
    if (down && (Math.abs(e.clientX - down.x) > 4 || Math.abs(e.clientY - down.y) > 4)) {
      down = null;
      window.__TAURI__.window.getCurrentWindow().startDragging().catch(() => {});
    } else if (!down) toVm(e, 0);
  });
  strip.addEventListener('mouseup', (e) => {
    if (!down || e.button !== 0) return;
    down = null;
    toVm(e, 1); toVm(e, 0);
  });
  strip.addEventListener('mouseleave', () => { down = null; });
}

listen('seamless-pos', (e) => { want = { x: e.payload.x, y: e.payload.y }; place(); });
connect().catch(() => {});
