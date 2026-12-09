// An extra screen of a VM in its own window (opened from the main window).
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
const params = new URLSearchParams(location.search);
const vmId = params.get('vm');
const n = Number(params.get('n'));
const status = document.getElementById('status');

// Same theme as the main window.
try {
  const p = JSON.parse(localStorage.getItem('yorvm-prefs') || '{}');
  if (p.theme && p.theme !== 'auto') document.documentElement.dataset.theme = p.theme;
  if (p.accent) document.documentElement.dataset.accent = p.accent;
} catch { /* default theme */ }

const remote = params.get('remote');

async function connect() {
  let port, password, title;
  if (remote) {
    // Screen of a VM on a remote computer: through an encrypted tunnel.
    const r = await invoke('remote_screen', { name: remote, id: vmId });
    port = r.ports[n - 1];
    password = r.password;
    title = `${vmId} on ${remote}${r.ports.length > 1 ? ` · screen ${n}` : ''}`;
    // Extra screens of the remote VM, each in its own window.
    if (n === 1) {
      const W = window.__TAURI__?.webviewWindow?.WebviewWindow;
      r.ports.slice(1).forEach((_, i) => {
        if (W) new W(`scherm-r${String(remote + vmId).replace(/[^a-zA-Z0-9]/g, '')}-${i + 2}`, { url: `scherm.html?remote=${encodeURIComponent(remote)}&vm=${encodeURIComponent(vmId)}&n=${i + 2}`, title: `${vmId} on ${remote} · screen ${i + 2}`, width: 1100, height: 660 });
      });
    }
  } else {
    const vms = await invoke('list_vms');
    const vm = vms.find((v) => v.id === vmId);
    const vnc = vm?.running ? vm.runtime?.vnc : null;
    port = vnc?.extra_ws_ports?.[n - 2];
    password = vnc?.password;
    title = `${vm?.name} · screen ${n}`;
  }
  if (!port) { status.textContent = 'The VM is not running, or does not have this screen.'; return; }
  const vm = { name: title, auto_resize: !remote };
  const vnc = { password };
  document.title = title;
  const rfb = new RFB(document.getElementById('screen'), `ws://127.0.0.1:${port}`, { credentials: { password: vnc.password } });
  rfb.scaleViewport = true;
  rfb.resizeSession = !!vm.auto_resize;
  rfb.focusOnClick = true;
  rfb.addEventListener('credentialsrequired', () => rfb.sendCredentials({ password: vnc.password }));
  rfb.addEventListener('connect', () => { status.textContent = title; });
  rfb.addEventListener('disconnect', () => { status.textContent = 'Connection lost: the VM stopped or restarted.'; });
}
connect().catch((e) => { status.textContent = `Error: ${e}`; });
