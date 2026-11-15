// Een extra scherm van een VM in een eigen venster (geopend vanuit het hoofdvenster).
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
const params = new URLSearchParams(location.search);
const vmId = params.get('vm');
const n = Number(params.get('n'));
const status = document.getElementById('status');

// Zelfde thema als het hoofdvenster.
try {
  const p = JSON.parse(localStorage.getItem('yorvm-prefs') || '{}');
  if (p.theme && p.theme !== 'auto') document.documentElement.dataset.theme = p.theme;
  if (p.accent) document.documentElement.dataset.accent = p.accent;
} catch { /* standaardthema */ }

const remote = params.get('remote');

async function connect() {
  let port, password, title;
  if (remote) {
    // Scherm van een VM op een externe computer: via een versleutelde tunnel.
    const r = await invoke('remote_screen', { name: remote, id: vmId });
    port = r.ports[n - 1];
    password = r.password;
    title = `${vmId} op ${remote}${r.ports.length > 1 ? ` · scherm ${n}` : ''}`;
    // Extra schermen van de externe VM elk in een eigen venster.
    if (n === 1) {
      const W = window.__TAURI__?.webviewWindow?.WebviewWindow;
      r.ports.slice(1).forEach((_, i) => {
        if (W) new W(`scherm-r${String(remote + vmId).replace(/[^a-zA-Z0-9]/g, '')}-${i + 2}`, { url: `scherm.html?remote=${encodeURIComponent(remote)}&vm=${encodeURIComponent(vmId)}&n=${i + 2}`, title: `${vmId} op ${remote} · scherm ${i + 2}`, width: 1100, height: 660 });
      });
    }
  } else {
    const vms = await invoke('list_vms');
    const vm = vms.find((v) => v.id === vmId);
    const vnc = vm?.running ? vm.runtime?.vnc : null;
    port = vnc?.extra_ws_ports?.[n - 2];
    password = vnc?.password;
    title = `${vm?.name} · scherm ${n}`;
  }
  if (!port) { status.textContent = 'De VM draait niet, of heeft dit scherm niet.'; return; }
  const vm = { name: title, auto_resize: !remote };
  const vnc = { password };
  document.title = title;
  const rfb = new RFB(document.getElementById('screen'), `ws://127.0.0.1:${port}`, { credentials: { password: vnc.password } });
  rfb.scaleViewport = true;
  rfb.resizeSession = !!vm.auto_resize;
  rfb.focusOnClick = true;
  rfb.addEventListener('credentialsrequired', () => rfb.sendCredentials({ password: vnc.password }));
  rfb.addEventListener('connect', () => { status.textContent = title; });
  rfb.addEventListener('disconnect', () => { status.textContent = 'Verbinding verbroken: de VM is gestopt of opnieuw gestart.'; });
}
connect().catch((e) => { status.textContent = `Fout: ${e}`; });
