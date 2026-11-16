// Seamless: een venster op je bureaublad dat precies een venster van de VM
// toont. Het hoofdvenster opent, verplaatst en sluit deze vensters; hier
// schuiven we alleen het zichtbare stuk van het VM-scherm mee.
import RFB from './vendor/novnc/core/rfb.js';
import { releaseCapture } from './vendor/novnc/core/util/events.js';

// noVNC vangt de muis tussen indrukken en loslaten met een onzichtbare laag over
// het hele venster. Laat je de knop los in een ander venster (b.v. een
// seamless-venster), dan blijft die laag staan en komt geen klik meer aan in de
// VM. Bij elk verlaten van het venster de vangst daarom loslaten.
window.addEventListener('blur', () => releaseCapture());
document.addEventListener('visibilitychange', () => releaseCapture());
document.addEventListener('mousedown', (e) => { if (e.target?.id === 'noVNC_mouse_capture_elem') releaseCapture(); }, true);

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const params = new URLSearchParams(location.search);
const vmId = params.get('vm');
let want = { x: Number(params.get('x')) || 0, y: Number(params.get('y')) || 0 };
// Titel van het venster in de VM (taakbalk en Alt+Tab), niet die van de pagina.
document.title = params.get('t') || 'VM';
let rfb = null;

// vol=1: dit venster toont het hele scherm van de VM (de vorm van het venster
// snijdt de vensters van de VM eruit); dan valt er niets te verschuiven.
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
  // Hele VM (seamless): beeld linksboven en op ware grootte, zodat elk punt in
  // dit venster precies hetzelfde punt in de VM is (de vorm van het venster
  // rekent daarmee). noVNC centreert anders een iets kleiner beeld.
  if (whole) {
    rfb.background = 'transparent';
    const pin = () => { if (rfb._canvas) rfb._canvas.style.margin = '0'; };
    pin();
    rfb.addEventListener('connect', pin);
  }
  // De viewport volgt de grootte van het venster; na een resize opnieuw plaatsen.
  new ResizeObserver(() => setTimeout(place, 0)).observe(document.getElementById('screen'));
  setInterval(place, 500);
}

// Titelbalk van het programma (bovenste strook, zonder de knoppen rechts):
// slepen verplaatst dit venster op je eigen bureaublad in plaats van het
// programma in de VM. Een gewone klik (zonder slepen) gaat wel naar de VM,
// zodat tabbladen en menu's in de titelbalk blijven werken.
// c=1: dialoog of menu bij een losgetrokken venster; volgt het programma, geen eigen sleepstrook.
if (!whole && params.get('c') !== '1') {
  const strip = document.createElement('div');
  strip.style.cssText = 'position:fixed;left:0;top:0;right:150px;height:34px;z-index:10;';
  document.body.append(strip);
  let down = null;
  const toVm = (e, mask) => {
    const loc = rfb?._display?._viewportLoc;
    if (!rfb?._sock || !loc) return;
    try { RFB.messages.pointerEvent(rfb._sock, Math.round(loc.x + e.clientX), Math.round(loc.y + e.clientY), mask); } catch { /* verbinding weg */ }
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
