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

function place() {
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
  rfb.clipViewport = true;
  rfb.focusOnClick = true;
  rfb.addEventListener('credentialsrequired', () => rfb.sendCredentials({ password: vnc.password }));
  rfb.addEventListener('connect', () => setTimeout(place, 50));
  // De viewport volgt de grootte van het venster; na een resize opnieuw plaatsen.
  new ResizeObserver(() => setTimeout(place, 0)).observe(document.getElementById('screen'));
  setInterval(place, 500);
}

listen('seamless-pos', (e) => { want = { x: e.payload.x, y: e.payload.y }; place(); });
connect().catch(() => {});
