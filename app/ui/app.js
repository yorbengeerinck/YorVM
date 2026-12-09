// YorVM UI: plain JavaScript (ES module), no bundler needed.
import RFB from './vendor/novnc/core/rfb.js';
import { releaseCapture } from './vendor/novnc/core/util/events.js';

// noVNC captures the mouse between press and release with an invisible layer over
// the whole window. If you release the button in another window (e.g. a
// seamless window), that layer stays and no click reaches the VM anymore.
// So release the capture every time the window is left.
window.addEventListener('blur', () => releaseCapture());
document.addEventListener('visibilitychange', () => releaseCapture());
document.addEventListener('mousedown', (e) => { if (e.target?.id === 'noVNC_mouse_capture_elem') releaseCapture(); }, true);
const T = window.__TAURI__;
const invoke = T.core.invoke;
const $ = (id) => document.getElementById(id);
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);

let host = null;
let templates = [];
let vms = [];
let selected = null;
let regions = [];
let yornets = [];

// ---------- Helpers ----------
function toast(msg, isError = false) {
  const t = $('toast');
  t.textContent = msg;
  t.className = 'toast' + (isError ? ' err' : '');
  clearTimeout(t._h);
  t._h = setTimeout(() => t.classList.add('hidden'), isError ? 8000 : 3500);
}

async function call(cmd, args, okMsg) {
  try {
    const r = await invoke(cmd, args);
    if (okMsg) toast(okMsg);
    return r;
  } catch (e) {
    toast(String(e), true);
    throw e;
  }
}

/** Shows a "busy" window during long work (converting disks, etc.). */
// Progress messages live in the top layer (popover): always above dialogs and
// without blocking the rest of the app, so you can keep working while something runs.
const busyTasks = new Set();
function renderBusy() {
  const d = $('busy');
  d.replaceChildren(...[...busyTasks].map((t) => {
    const box = document.createElement('div');
    box.className = 'busy-box';
    const sp = document.createElement('span');
    sp.className = 'spinner';
    const tx = document.createElement('span');
    tx.textContent = t.text;
    box.append(sp, tx);
    return box;
  }));
  const open = d.matches(':popover-open');
  if (!busyTasks.size) { if (open) d.hidePopover(); return; }
  if (open) d.hidePopover(); // show again: moves back to the top of the top layer
  d.showPopover();
}
const showModalOrig = HTMLDialogElement.prototype.showModal;
HTMLDialogElement.prototype.showModal = function () { showModalOrig.call(this); if (busyTasks.size) renderBusy(); };
async function busy(text, promise) {
  const t = { text };
  busyTasks.add(t);
  renderBusy();
  try { return await promise; } finally { busyTasks.delete(t); renderBusy(); }
}

// Closing while a VM is running: YorVM only closes when all VMs have stopped.
// First gracefully (power button, the OS in the VM shuts itself down), with the option
// to stop forcibly if a VM does not respond.
let quitBusy = false;
T.event?.listen?.('close-requested', async () => {
  if (quitBusy) { $('quit-dialog').showModal(); return; }
  const n = await invoke('running_count').catch(() => 1);
  if (!n) { invoke('quit_app'); return; }
  const ok = await confirmBox(`${n === 1 ? '1 VM is still running' : `${n} VMs are still running`}. YorVM will shut ${n === 1 ? 'it' : 'them'} down gracefully now (like the power button) and then close itself.\n\nContinue?`);
  if (!ok) return;
  quitBusy = true;
  const dlg = $('quit-dialog');
  const started = Date.now();
  $('quit-status').textContent = 'Shutting down VMs…';
  $('quit-hint').hidden = true;
  dlg.showModal();
  let left = await invoke('stop_all', { force: false }).catch(() => n);
  let lastPoke = Date.now();
  while (quitBusy && left > 0) {
    await new Promise((r) => setTimeout(r, 1000));
    left = await invoke('running_count').catch(() => left);
    const secs = Math.round((Date.now() - started) / 1000);
    $('quit-status').textContent = `Still running: ${left === 1 ? '1 VM' : `${left} VMs`} (${secs} s). YorVM closes as soon as everything has stopped.`;
    // Some systems ignore the first press (e.g. a locked screen).
    if (Date.now() - lastPoke > 20000) { lastPoke = Date.now(); invoke('stop_all', { force: false }).catch(() => {}); }
    if (secs >= 30) $('quit-hint').hidden = false;
  }
  if (quitBusy) { dlg.close(); invoke('quit_app'); }
});
$('quit-force')?.addEventListener('click', async () => {
  const ok = await confirmBox('Forcing a stop is like pulling the plug: unsaved work in the VM will be lost. Continue?');
  if (ok) await invoke('stop_all', { force: true }).catch(() => {});
});
$('quit-dialog')?.addEventListener('cancel', (e) => { e.preventDefault(); $('quit-cancel').click(); });
$('quit-cancel')?.addEventListener('click', () => {
  quitBusy = false;
  invoke('cancel_quit').catch(() => {});
  $('quit-dialog').close();
  toast('Closing cancelled. VMs that were already shutting down will continue.');
});

async function confirmBox(msg) {
  if (T.dialog?.ask) return T.dialog.ask(msg, { title: 'YorVM', kind: 'warning', okLabel: 'Yes', cancelLabel: 'No' });
  return window.confirm(msg);
}

/**
 * Ask for a password. `confirm` = type it twice (new password).
 * Returns the text, or null when Cancel is pressed.
 */
function askPassword({ title = 'Password', text = '', confirm = false } = {}) {
  return new Promise((resolve) => {
    const d = $('pw-dialog');
    $('pw-title').textContent = title;
    $('pw-text').textContent = text;
    $('pw-input').value = '';
    $('pw-again').value = '';
    $('pw-error').textContent = '';
    $('pw-again-row').classList.toggle('hidden', !confirm);
    let done = false;
    const finish = (v) => { if (!done) { done = true; resolve(v); } };
    $('pw-form').onsubmit = (e) => {
      e.preventDefault();
      const v = $('pw-input').value;
      if (!v) { $('pw-error').textContent = 'Please enter a password'; return; }
      if (confirm && v !== $('pw-again').value) { $('pw-error').textContent = 'The passwords do not match'; return; }
      d.close();
      finish(v);
    };
    d.onclose = () => finish(null);
    d.showModal();
    $('pw-input').focus();
  });
}

/** Password when the VM is encrypted; `undefined` if the user cancels. */
async function vmPassword(vm, why) {
  if (!vm?.encrypted) return null;
  const pw = await askPassword({ title: vm.name, text: why || 'This VM is encrypted.' });
  return pw === null ? undefined : pw;
}

const netName = (id) => yornets.find((n) => n.id === id)?.name ?? id;
function netLabel(m) {
  if (m === 'nat') return 'NAT';
  if (m === 'none') return 'none';
  if (m?.yornet) return netName(m.yornet);
  if (m?.bridged) return `bridged (${m.bridged})`;
  return String(m);
}
const hex4 = (n) => n.toString(16).padStart(4, '0');

document.querySelectorAll('dialog .cancel').forEach((b) => (b.onclick = () => b.closest('dialog').close()));

const ARCH_LABEL = { x86_64: 'x86_64', aarch64: 'ARM64', riscv64: 'RISC-V' };
const OS_LABEL = { linux: 'Linux', windows: 'Windows', macos: 'macOS', freebsd: 'FreeBSD', netbsd: 'NetBSD', other: 'unknown' };
const current = () => vms.find((v) => v.id === selected);

// ---------- Loading ----------
async function init() {
  host = await call('host_info');
  templates = await call('list_templates');
  document.title = host.app_name;
  $('app-name').textContent = host.app_name;
  const accel = host.info.native_accel ? host.info.native_accel.toUpperCase() : 'none (emulation only)';
  $('host-line').innerHTML = `${OS_LABEL[host.info.os]} · ${ARCH_LABEL[host.info.arch] ?? '?'}<br>Accelerator: ${accel}`;
  $('qemu-warning').classList.toggle('hidden', host.qemu_found);
  $('n-template').innerHTML = templates.map((t) => `<option value="${t.key}">${esc(t.label)}</option>`).join('');
  regions = await call('list_regions');
  $('n-region').innerHTML = regions.map((r) => `<option value="${r.key}">${esc(r.label)}</option>`).join('');
  await loadNets();
  await refresh();
  setInterval(refresh, 3000);
  checkUpdate();
  loadChecks();
}

async function loadNets() {
  yornets = await invoke('list_yornets').catch(() => yornets);
}

let guestTools = '';
const GT = { ready: 'ready (virtio-win CD attached to the VM)', absent: 'will be fetched when needed', failed: 'download failed; will be retried' };
async function refresh() {
  vms = await invoke('list_vms').catch(() => vms);
  if (vms.some((v) => v.windows_guest)) {
    const st = await invoke('guest_tools_status').catch(() => null);
    if (st) guestTools = st.state === 'downloading' ? `downloading… ${st.percent}%` : GT[st.state];
  }
  if (selected && !current()) selected = null;
  renderList();
  renderDetail();
}

// ---------- List ----------
function renderList() {
  $('vm-list').replaceChildren(...vms.map((vm) => {
    const b = document.createElement('button');
    b.className = 'vm-item' + (vm.id === selected ? ' active' : '');
    b.innerHTML = `<span class="dot ${vm.running ? 'on' : ''}"></span><span></span>`;
    b.lastChild.textContent = vm.name;
    b.onclick = () => { selected = vm.id; renderList(); renderDetail(true); };
    return b;
  }));
}

// ---------- Detail ----------
let lastDetailId = null;
function renderDetail(forceSnaps = false) {
  const vm = current();
  $('empty').classList.toggle('hidden', !!vm);
  $('detail').classList.toggle('hidden', !vm);
  $('empty-hint').textContent = vms.length ? 'Choose a VM on the left.' : 'Create your first VM on the left, or import one from VirtualBox or VMware.';
  if (!vm) { updateScreen(null); return; }

  $('d-name').textContent = vm.name;
  const rt = vm.runtime;
  const speedBadge = rt
    ? (rt.accelerator && rt.accelerator !== 'tcg'
        ? `<span class="badge ok">${esc(rt.accelerator.toUpperCase())} active</span>`
        : `<span class="badge ${rt.accel_fallback ? 'warn' : 'slow'}">emulation (TCG)</span>`)
    : (vm.native ? '<span class="badge ok">native speed</span>' : '<span class="badge slow">emulation (slower)</span>');
  const TPM_LABEL = { emulated: 'TPM 2.0', bypass: 'TPM check skipped', missing: 'no TPM (swtpm missing)' };
  $('d-badges').innerHTML = [
    `<span class="badge">${ARCH_LABEL[vm.arch]}</span>`,
    speedBadge,
    rt?.secure_boot ? '<span class="badge ok">Secure Boot</span>' : '',
    rt && TPM_LABEL[rt.tpm] ? `<span class="badge ${rt.tpm === 'emulated' ? 'ok' : 'slow'}">${TPM_LABEL[rt.tpm]}</span>` : '',
    vm.cloned_from ? `<span class="badge">clone of ${esc(vm.cloned_from)}</span>` : '',
    vm.encrypted ? '<span class="badge ok">encrypted</span>' : '',
    rt?.unattended ? '<span class="badge ok">automatic installation</span>' : '',
    vm.paused ? `<span class="badge slow">${{ suspended: 'sleeping', 'io-error': 'disk error' }[vm.state] || 'paused'}</span>`
      : vm.running ? '<span class="badge ok">running</span>' : '<span class="badge">off</span>',
  ].join('');

  const r = vm.running;
  $('d-start').classList.toggle('hidden', r);
  for (const id of ['d-stop', 'd-kill', 'd-reset']) $(id).classList.toggle('hidden', !r);
  // During an automatic installation there is no SSH server running yet.
  $('d-ssh').classList.toggle('hidden', !r || !!vm.windows_guest || !!vm.runtime?.unattended);
  $('d-pause').classList.toggle('hidden', !r || vm.paused);
  $('d-resume').classList.toggle('hidden', !r || !vm.paused);
  $('d-delete').disabled = r;
  $('d-window').parentElement.classList.toggle('hidden', r);
  for (const id of ['t-settings', 't-clone', 't-export', 't-check', 't-crypt']) $(id).disabled = r;
  $('tools-hint').classList.toggle('hidden', !r);

  const warn = $('accel-warning');
  warn.classList.toggle('hidden', !rt?.accel_fallback);
  if (rt?.accel_fallback) warn.textContent = 'Hardware acceleration does not work; the VM runs through emulation and is therefore slow. ' + (rt.accel_fallback_reason ? 'Reason: ' + rt.accel_fallback_reason : host.accel_help);

  const fw = vm.secure_boot ? 'UEFI + Secure Boot' : (vm.uefi || vm.arch !== 'x86_64') ? 'UEFI' : 'BIOS';
  const pf = vm.port_forwards.map((p) => `${p.protocol} ${p.host_port}→${p.guest_port}`).join(', ');
  const rows = [
    ['CPUs', vm.cpus],
    ['Memory', `${vm.memory_mb} MB`],
    ['Disk', `${vm.disk_gb} GB (${vm.disk_bus})`],
    ['Firmware', fw + (vm.tpm ? ' + TPM' : '')],
    ['Network', [vm.network, ...vm.extra_nics].map(netLabel).join(' + ') + ` (${vm.nic})`],
    ['Ports', pf || '-'],
    ['USB', vm.usb_devices.map((d) => d.name || `${hex4(d.vendor_id)}:${hex4(d.product_id)}`).join(', ') || '-'],
    ['Shared folders', vm.shares.map((x) => x.name + (x.read_only ? ' (read-only)' : '')).join(', ') || '-'],
    ['Sound', vm.sound ? (rt ? (rt.audio ? `on (${rt.audio})` : 'on, but no sound system found') : 'on') : 'off'],
    ['Clipboard', vm.clipboard ? 'shared' : 'off'],
    ['Screens', vm.windows_guest || !(vm.screens > 1) ? '1' : String(vm.screens)],
    ...(vm.extra_args?.length ? [['QEMU arguments', vm.extra_args.join(' ')]] : []),
    ['Encryption', vm.encrypted ? 'AES-256 (LUKS)' : 'off'],
    ...(vm.windows_guest ? [['Drivers in the VM', guestTools]] : []),
    ['ISO', vm.iso ?? '-'],
    ['Notes', vm.notes || '-'],
    ['QEMU log', `${host.data_dir}/${vm.id}/qemu.log`],
  ];
  $('d-config').innerHTML = rows.map(([k]) => `<dt>${k}</dt><dd></dd>`).join('');
  $('d-config').querySelectorAll('dd').forEach((dd, i) => (dd.textContent = rows[i][1]));

  updateScreen(vm);
  renderShares(vm);
  if (forceSnaps || lastDetailId !== vm.id) loadSnapshots();
  lastDetailId = vm.id;
}

async function loadSnapshots() {
  const id = selected;
  const list = $('snap-list');
  let nodes = [];
  try { nodes = await invoke('snapshot_tree', { id }); } catch { /* disk busy or QEMU missing */ }
  if (id !== selected) return;
  if (!nodes.length) { list.innerHTML = '<li class="muted">No snapshots yet</li>'; return; }
  const kids = (p) => nodes.filter((n) => (n.parent ?? null) === p);
  const build = (parent) => kids(parent).map((n) => {
    const li = document.createElement('li');
    const row = document.createElement('div');
    row.className = 'snap-node' + (n.current ? ' current' : '');
    const label = document.createElement('span');
    const name = Object.assign(document.createElement('span'), { className: 'name' + (n.auto ? ' muted' : ''), textContent: n.name });
    const when = Object.assign(document.createElement('div'), {
      className: 'when',
      textContent: new Date(n.date * 1000).toLocaleString() + (n.with_memory ? ' · with memory' : ''),
    });
    label.append(name, when);
    const btns = document.createElement('span');
    btns.className = 'row';
    const apply = Object.assign(document.createElement('button'), { className: 'mini', textContent: 'Restore' });
    apply.onclick = () => snapAction(id, 'apply', n.name);
    const del = Object.assign(document.createElement('button'), { className: 'mini danger', textContent: 'Delete' });
    del.onclick = () => snapAction(id, 'delete', n.name);
    btns.append(apply, del);
    row.append(label, btns);
    li.append(row);
    const sub = build(n.name);
    if (sub.length) {
      const ul = document.createElement('ul');
      ul.append(...sub);
      li.append(ul);
    }
    return li;
  });
  list.replaceChildren(...build(null));
}

async function snapAction(id, action, name) {
  const vm = vms.find((v) => v.id === id);
  if (action === 'apply' && !(await confirmBox(`Restore the VM to "${name}"?\nThe current state is first saved automatically as a safety net.`))) return;
  if (action === 'delete' && !(await confirmBox(`Delete snapshot "${name}"?`))) return;
  const password = vm?.running ? null : await vmPassword(vm);
  if (password === undefined) return;
  const msg = { create: 'Snapshot created', apply: 'Restored (safety snapshot created)', delete: 'Snapshot deleted' }[action];
  const busyText = { create: 'Creating snapshot…', apply: 'Restoring snapshot…', delete: 'Deleting snapshot…' }[action];
  try {
    const note = await busy(busyText, call('snapshot', { id, action, name, password }, msg));
    if (note) toast(note);
  } catch { /* already shown */ }
  loadSnapshots();
}

// ---------- VM actions ----------
const act = (fn) => async () => { try { await fn(); } catch { /* already shown */ } finally { refresh(); } };

async function startVm(bootIso) {
  const btns = [$('d-start')];
  btns.forEach((b) => (b.disabled = true));
  toast('Starting VM…');
  try {
    const password = await vmPassword(current(), 'This VM is encrypted. Enter the password to start it.');
    if (password === undefined) return;
    const info = await call('start_vm', { id: selected, bootIso, window: $('d-window').checked, password });
    toast(info.accel_fallback ? 'Started, but without hardware acceleration' : 'VM started', info.accel_fallback);
  } finally {
    btns.forEach((b) => (b.disabled = false));
  }
}
// Plain click: YorVM decides itself (empty disk + ISO = install).
// Shift+click: boot from the ISO once, for experts (recovery ISO etc.).
$('d-start').onclick = (e) => act(() => startVm(e.shiftKey && !!current()?.iso))();
$('d-pause').onclick = act(() => call('pause_vm', { id: selected, pause: true }, 'Paused'));
$('d-resume').onclick = act(() => call('pause_vm', { id: selected, pause: false }, 'Resumed'));
// Terminal (SSH): remember the user name per VM (on this computer only).
const sshKey = (id) => `yorvm-ssh-user:${id}`;
async function openSsh(user) {
  $('ssh-error').textContent = '';
  try {
    const port = await busy('Opening terminal…', invoke('open_ssh', { id: selected, user }));
    try { localStorage.setItem(sshKey(selected), user); } catch { /* just not remembered */ }
    toast(`Terminal opened: ssh to port ${port}. The first time, ssh asks whether you trust the VM (yes) and for your password.`);
    return true;
  } catch (e) { $('ssh-error').textContent = String(e); return false; }
}
$('d-ssh').onclick = async () => {
  let saved = null;
  try { saved = localStorage.getItem(sshKey(selected)); } catch { /* no storage */ }
  if (saved) { if (!(await openSsh(saved))) { $('ssh-user').value = saved; $('ssh-dialog').showModal(); } return; }
  $('ssh-user').value = '';
  $('ssh-error').textContent = '';
  $('ssh-dialog').showModal();
};
$('ssh-form').onsubmit = async (e) => {
  e.preventDefault();
  if (await openSsh($('ssh-user').value.trim())) $('ssh-dialog').close();
};

$('d-reset').onclick = act(async () => {
  if (await confirmBox('Restart the VM? Unsaved work in the VM will be lost.')) {
    await call('reset_vm', { id: selected }, 'VM is restarting');
  }
});
$('d-stop').onclick = act(() => call('stop_vm', { id: selected, force: false }, 'Shutdown signal sent'));
$('d-kill').onclick = act(async () => {
  if (await confirmBox('Force the VM off? This is like pulling the plug.')) {
    await call('stop_vm', { id: selected, force: true }, 'VM stopped');
  }
});
$('d-delete').onclick = act(async () => {
  const vm = current();
  if (await confirmBox(`Permanently delete "${vm.name}" and its virtual disk?`)) {
    await call('delete_vm', { id: selected }, 'VM deleted');
    selected = null;
  }
});
$('snap-form').onsubmit = async (e) => {
  e.preventDefault();
  const name = $('snap-name').value.trim();
  await snapAction(selected, 'create', name);
  $('snap-name').value = '';
};
$('s-cad').onclick = () => call('send_ctrl_alt_del', { id: selected });
$('s-full').onclick = () => $('screen').requestFullscreen?.();

// ---------- New VM ----------
function applyTemplate() {
  const t = templates.find((x) => x.key === $('n-template').value);
  $('n-cpus').value = t.cpus;
  $('n-mem').value = t.memory_mb;
  $('n-disk').value = t.disk_gb;
  $('n-note').textContent = t.note;
  const native = host.info.arch === t.arch && host.info.native_accel;
  $('n-speed').textContent = native
    ? 'Runs at native speed on this computer.'
    : 'This architecture is emulated on this computer and is noticeably slower.';
}
$('n-template').onchange = () => { applyTemplate(); detectInstaller(); };
$('btn-new').onclick = async () => {
  $('new-form').reset();
  $('n-error').textContent = '';
  const fillNet = () => {
    const keep = $('n-net').value;
    $('n-net').innerHTML = '<option value="nat">NAT (internet via this computer)</option>'
      + yornets.map((n) => `<option value="yornet:${esc(n.id)}">${esc(n.name)} (${esc(n.subnet)}/${n.prefix})</option>`).join('')
      + '<option value="none">No network</option>';
    if (keep) $('n-net').value = keep;
    if (!$('n-net').value) $('n-net').value = 'nat';
  };
  fillNet();
  loadNets().then(fillNet);
  $('n-auto-fields').classList.add('hidden');
  $('n-crypt-fields').classList.add('hidden');
  $('n-region').value = 'nl-BE';
  applyTemplate();
  detectInstaller();
  $('new-dialog').showModal();
};
$('n-auto').onchange = () => $('n-auto-fields').classList.toggle('hidden', !$('n-auto').checked);
$('n-crypt').onchange = () => $('n-crypt-fields').classList.toggle('hidden', !$('n-crypt').checked);
$('n-iso').onchange = detectInstaller;
$('n-name').oninput = () => {
  if (!$('n-host').dataset.touched) $('n-host').value = $('n-name').value.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 15);
};
$('n-host').oninput = () => { $('n-host').dataset.touched = '1'; };
const INSTALLER_LABEL = { windows: 'Windows', ubuntu: 'Ubuntu', debian: 'Debian' };
async function detectInstaller() {
  const iso = $('n-iso').value.trim();
  const t = templates.find((x) => x.key === $('n-template').value);
  $('n-key-row').classList.toggle('hidden', !t?.windows_guest);
  $('n-desktop-row').classList.toggle('hidden', !!t?.windows_guest);
  if (!iso) { $('n-auto-detect').textContent = 'Choose an ISO first. Supported: Windows 10/11, Ubuntu 22.04+ and Debian.'; return; }
  const kind = await invoke('detect_installer', { path: iso }).catch(() => null);
  $('n-auto-detect').textContent = kind
    ? `${INSTALLER_LABEL[kind]} installation recognised: can be fully automatic.`
    : 'This ISO is not recognised for automatic installation (you install it as usual).';
  $('n-auto').disabled = !kind;
  if (!kind) { $('n-auto').checked = false; $('n-auto-fields').classList.add('hidden'); }
}
function parseNet(v) {
  if (v === 'nat' || v === 'none') return v;
  if (v.startsWith('yornet:')) return { yornet: v.slice(7) };
  if (v.startsWith('bridged:')) return { bridged: v.slice(8) };
  return 'nat';
}
async function browseIso(input) {
  if (!T.dialog?.open) { input.focus(); return; }
  const p = await T.dialog.open({ filters: [{ name: 'Disk image', extensions: ['iso', 'img'] }] });
  if (p) input.value = p;
}
$('n-browse').onclick = async () => { await browseIso($('n-iso')); detectInstaller(); };
$('new-form').onsubmit = async (e) => {
  e.preventDefault();
  if ($('n-crypt').checked && $('n-cpass').value !== $('n-cpass2').value) {
    $('n-error').textContent = 'The encryption passwords do not match';
    return;
  }
  if ($('n-crypt').checked && !$('n-cpass').value) {
    $('n-error').textContent = 'Choose a password for the encryption';
    return;
  }
  const auto = $('n-auto').checked ? {
    username: $('n-user').value.trim(),
    password: $('n-pass').value,
    full_name: $('n-full').value.trim(),
    hostname: $('n-host').value.trim(),
    region: $('n-region').value,
    product_key: $('n-key').value.trim().toUpperCase(),
    desktop: $('n-desktop').checked,
  } : null;
  $('n-create').disabled = true;
  try {
    const vm = await busy('Creating VM…', invoke('create_vm', {
      req: {
        template: $('n-template').value,
        name: $('n-name').value.trim(),
        iso: $('n-iso').value.trim() || null,
        cpus: +$('n-cpus').value,
        memory_mb: +$('n-mem').value,
        disk_gb: +$('n-disk').value,
        encrypt_password: $('n-crypt').checked ? $('n-cpass').value : null,
        unattended: auto,
        network: parseNet($('n-net').value),
      },
    }));
    $('new-dialog').close();
    selected = vm.id;
    toast(auto ? `"${vm.name}" created. Click "Start": the installation runs by itself.` : `"${vm.name}" created`);
    await refresh();
  } catch (err) {
    $('n-error').textContent = String(err);
  } finally {
    $('n-create').disabled = false;
  }
};

// ---------- Settings ----------
let editing = null;
document.querySelectorAll('#set-tabs button').forEach((b) => (b.onclick = () => {
  document.querySelectorAll('#set-tabs button').forEach((x) => x.classList.toggle('active', x === b));
  document.querySelectorAll('#set-form .tab').forEach((t) => t.classList.toggle('hidden', t.dataset.tab !== b.dataset.tab));
}));

function pfRow(pf = { protocol: 'tcp', host_port: '', guest_port: '', expose_to_lan: false }) {
  const tr = document.createElement('tr');
  tr.innerHTML = `
    <td><select class="pf-proto"><option value="tcp">TCP</option><option value="udp">UDP</option></select></td>
    <td><input class="pf-host" type="number" min="1" max="65535" required></td>
    <td><input class="pf-guest" type="number" min="1" max="65535" required></td>
    <td><input class="pf-lan" type="checkbox"></td>
    <td><button type="button" class="mini danger">Clear</button></td>`;
  tr.querySelector('.pf-proto').value = pf.protocol;
  tr.querySelector('.pf-host').value = pf.host_port;
  tr.querySelector('.pf-guest').value = pf.guest_port;
  tr.querySelector('.pf-lan').checked = pf.expose_to_lan;
  tr.querySelector('button').onclick = () => tr.remove();
  return tr;
}
$('pf-add').onclick = () => $('pf-rows').append(pfRow());

$('t-settings').onclick = async () => {
  // Open right away with what we already know; fresh data follows afterwards.
  const v = structuredClone(current());
  for (const k of ['running', 'paused', 'native', 'runtime', 'mac_addresses']) delete v[k];
  editing = v;
  $('s-name').value = v.name;
  $('s-iso').value = v.iso ?? '';
  $('s-clipboard').checked = v.clipboard;
  $('s-exchange').checked = !!v.exchange;
  $('s-notes').value = v.notes ?? '';
  $('s-cpus').value = v.cpus;
  $('s-mem').value = v.memory_mb;
  $('s-disk').value = v.disk_gb;
  $('s-disk').min = v.disk_gb;
  $('s-bus').value = v.disk_bus;
  $('s-nic').value = v.nic;
  $('s-fw').value = v.secure_boot ? 'uefi-sb' : v.uefi ? 'uefi' : 'bios';
  $('s-fw').disabled = v.arch !== 'x86_64';
  $('s-bus').querySelector('[value=sata]').disabled = v.arch !== 'x86_64';
  $('s-tpm').checked = v.tpm;
  const fillNics = () => {
    $('nic-rows').replaceChildren(...[v.network, ...v.extra_nics].map((m) => nicRow(m)));
    renumberNics();
    $('bridge-help').textContent = bridges.help;
    $('bridge-help').classList.toggle('hidden', !bridges.help);
  };
  fillNics();
  // Fetch the networks and network cards of the host in the background.
  Promise.all([loadNets(), invoke('bridge_info').then((b) => { bridges = b; }).catch(() => {})]).then(() => {
    if ($('set-dialog').open && editing === v) {
      const chosen = nicValues();
      fillNics();
      [...$('nic-rows').querySelectorAll('.nic-mode')].forEach((sel, i) => { if (chosen[i]) sel.value = nicValue(chosen[i]); });
    }
  });
  $('pf-rows').replaceChildren(...v.port_forwards.map(pfRow));
  $('share-rows').replaceChildren(...v.shares.map(shareRow));
  $('s-sound').checked = v.sound;
  $('s-station').checked = v.guest_station !== false;
  $('s-cpucompat').checked = !!v.cpu_compat;
  $('s-resize').checked = v.auto_resize;
  $('s-screens').value = String(v.windows_guest ? 1 : (v.screens ?? 1));
  $('s-screens').disabled = !!v.windows_guest;
  loadUsbSettings(v);
  loadPciSettings(v);
  $('s-extra').value = v.extra_args.join('\n');
  $('s-error').textContent = '';
  document.querySelector('#set-tabs button').click();
  $('set-dialog').showModal();
  // Latest version of the config (e.g. after a change elsewhere) follows afterwards.
  invoke('get_vm', { id: v.id }).then((fresh) => { if (editing === v) Object.assign(v, fresh); }).catch(() => {});
};
$('s-browse').onclick = () => browseIso($('s-iso'));
$('set-form').onsubmit = async (e) => {
  e.preventDefault();
  const fw = $('s-fw').value;
  const config = {
    ...editing,
    name: $('s-name').value.trim(),
    iso: $('s-iso').value.trim() || null,
    clipboard: $('s-clipboard').checked,
    exchange: $('s-exchange').checked,
    notes: $('s-notes').value,
    cpus: +$('s-cpus').value,
    memory_mb: +$('s-mem').value,
    disk_gb: +$('s-disk').value,
    disk_bus: $('s-bus').value,
    nic: $('s-nic').value,
    uefi: fw !== 'bios',
    secure_boot: fw === 'uefi-sb',
    tpm: $('s-tpm').checked,
    network: nicValues()[0] ?? 'none',
    extra_nics: nicValues().slice(1),
    shares: [...$('share-rows').children].map((tr) => ({
      name: tr.querySelector('.sh-name').value.trim(),
      path: tr.querySelector('.sh-path').value.trim(),
      read_only: tr.querySelector('.sh-ro').checked,
    })),
    usb_devices: [...$('usb-rows').querySelectorAll('input:checked')].map((c) => JSON.parse(c.value)),
    pci_devices: [...$('pci-rows').querySelectorAll('input:checked')].map((c) => JSON.parse(c.value)),
    sound: $('s-sound').checked,
    guest_station: $('s-station').checked,
    cpu_compat: $('s-cpucompat').checked,
    auto_resize: $('s-resize').checked,
    screens: +$('s-screens').value,
    port_forwards: [...$('pf-rows').children].map((tr) => ({
      protocol: tr.querySelector('.pf-proto').value,
      host_port: +tr.querySelector('.pf-host').value,
      guest_port: +tr.querySelector('.pf-guest').value,
      expose_to_lan: tr.querySelector('.pf-lan').checked,
    })),
    extra_args: $('s-extra').value.split('\n').map((l) => l.trim()).filter(Boolean),
  };
  $('s-save').disabled = true;
  try {
    const grows = config.disk_gb > editing.disk_gb;
    const password = grows ? await vmPassword(editing, 'The disk is being enlarged; the password is needed for that.') : null;
    if (password === undefined) return;
    await busy(grows ? 'Enlarging disk…' : 'Saving…', invoke('update_vm', { config, password }));
    await loadNets();
    $('set-dialog').close();
    toast(grows ? 'Saved. Now also enlarge the partition inside the VM.' : 'Settings saved');
    refresh();
  } catch (err) {
    $('s-error').textContent = String(err);
  } finally {
    $('s-save').disabled = false;
  }
};

// ---------- Clone ----------
$('t-clone').onclick = () => {
  $('c-name').value = `${current().name} (clone)`;
  $('c-error').textContent = '';
  $('clone-dialog').showModal();
};
$('clone-form').onsubmit = async (e) => {
  e.preventDefault();
  const linked = document.querySelector('input[name=c-type]:checked').value === 'linked';
  const password = await vmPassword(current(), 'The clone stays encrypted with the same password.');
  if (password === undefined) return;
  try {
    const vm = await busy(linked ? 'Creating linked clone…' : 'Creating full copy…',
      invoke('clone_vm', { id: selected, name: $('c-name').value.trim(), linked, password }));
    $('clone-dialog').close();
    selected = vm.id;
    toast(`"${vm.name}" created`);
    refresh();
  } catch (err) {
    $('c-error').textContent = String(err);
  }
};

// ---------- Import ----------
let importPath = null;
const KIND_LABEL = { ova: 'OVA package', ovf: 'OVF', virtualbox: 'VirtualBox machine', vmware: 'VMware machine', disk: 'Loose disk' };
let importing = false; // no second import while one is running
$('btn-import').onclick = async () => {
  if (importing) return;
  if (!T.dialog?.open) { toast('File picker not available', true); return; }
  const p = await T.dialog.open({
    filters: [
      { name: 'Virtual machines', extensions: ['ova', 'ovf', 'vbox', 'vmx', 'vdi', 'vmdk', 'vhd', 'vhdx', 'qcow2', 'img', 'raw'] },
      { name: 'All files', extensions: ['*'] },
    ],
  });
  if (!p) return;
  let plan;
  try { plan = await busy('Inspecting file…', call('inspect_import', { path: p })); } catch { return; }
  importPath = p;
  $('i-source').textContent = p;
  const rows = [
    ['Source', KIND_LABEL[plan.kind] ?? plan.kind],
    ['Name', plan.name],
    ['CPUs', plan.cpus ?? 'default'],
    ['Memory', plan.memory_mb ? `${plan.memory_mb} MB` : 'default'],
    ['Firmware', plan.uefi ? 'UEFI' : 'BIOS'],
    ['System', { windows: 'Windows', linux: 'Linux', other: 'unknown' }[plan.family]],
    ['Disk', plan.disks[0] ?? '(none found)'],
  ];
  $('i-plan').innerHTML = rows.map(([k]) => `<dt>${k}</dt><dd></dd>`).join('');
  $('i-plan').querySelectorAll('dd').forEach((dd, i) => (dd.textContent = rows[i][1]));
  const STATUS = { native: 'Native', adapted: 'Adapted', conditional: 'Conditional', unsupported: 'Not supported' };
  $('i-report').innerHTML = (plan.report ?? []).map((r) =>
    `<tr><td>${esc(r.area)}</td><td><span class="cbadge ${esc(r.status)}">${STATUS[r.status] ?? esc(r.status)}</span></td><td>${esc(r.detail)}</td></tr>`).join('');
  const blocked = (plan.report ?? []).some((r) => r.status === 'unsupported');
  $('i-warnings').innerHTML = plan.warnings.map((w) => `<li>${esc(w)}</li>`).join('');
  $('i-name').value = plan.name;
  $('i-error').textContent = '';
  $('i-go').disabled = !plan.disks.length || blocked;
  $('import-dialog').showModal();
};
$('import-form').onsubmit = async (e) => {
  e.preventDefault();
  if (importing) return;
  // Close the import window right away: only the small progress message stays.
  const name = $('i-name').value.trim();
  importing = true;
  $('i-go').disabled = true;
  $('btn-import').disabled = true;
  $('import-dialog').close();
  let vm;
  try {
    vm = await busy('Importing and converting disk… (can take a while for large disks)',
      invoke('import_vm', { path: importPath, name }));
  } catch (err) {
    toast(String(err), true);
    $('i-error').textContent = String(err);
    $('import-dialog').showModal();
    return;
  } finally {
    importing = false;
    $('i-go').disabled = false;
    $('btn-import').disabled = false;
  }
  selected = vm.id;
  toast(`"${vm.name}" imported`);
  refresh();
  runTestStart(vm);
};

// ---------- Drag files to the exchange folder ----------
function dropHint(on) { $('drop-hint').classList.toggle('hidden', !on); }
if (T.event?.listen) {
  T.event.listen('tauri://drag-enter', () => { if (selected) dropHint(true); });
  T.event.listen('tauri://drag-leave', () => dropHint(false));
  T.event.listen('tauri://drag-drop', async (e) => {
    dropHint(false);
    const paths = e.payload?.paths ?? [];
    if (!selected || !paths.length) return;
    try {
      const names = await busy('Copying to the exchange folder…', invoke('drop_files', { id: selected, paths }));
      toast(names.length ? `${names.length} item(s) ready in the VM (shared folder Exchange)` : 'Nothing copied');
    } catch (err) { toast(String(err), true); }
  });
}

// ---------- Preferences: theme, layout, REST API ----------
const PREF_KEYS = ['theme', 'accent', 'side', 'compact', 'quality', 'fps', 'autotest'];
function loadPrefs() {
  const out = { theme: 'auto', accent: 'blue', side: 'normal', compact: false, quality: 'sharp', fps: '0', autotest: true };
  try { Object.assign(out, JSON.parse(localStorage.getItem('yorvm-prefs') || '{}')); } catch { /* no storage: defaults */ }
  if (!['fast', 'balanced', 'sharp'].includes(out.quality)) out.quality = 'sharp'; // e.g. the removed test profile 'raw'
  return out;
}
function applyPrefs(p) {
  const r = document.documentElement;
  if (p.theme === 'auto') r.removeAttribute('data-theme'); else r.dataset.theme = p.theme;
  // The title bar of the window (Windows) also follows the chosen theme.
  try { window.__TAURI__?.window?.getCurrentWindow?.().setTheme(p.theme === 'auto' ? null : p.theme).catch(() => {}); } catch { /* old version */ }
  r.dataset.accent = p.accent;
  r.dataset.side = p.side;
  document.body.classList.toggle('compact', !!p.compact);
}
function savePrefs(p) {
  try { localStorage.setItem('yorvm-prefs', JSON.stringify(Object.fromEntries(PREF_KEYS.map((k) => [k, p[k]])))); } catch { /* just not saved */ }
  applyPrefs(p);
}
applyPrefs(loadPrefs());

function showApi(a) {
  $('p-api').checked = a.enabled && a.running;
  $('p-api-info').classList.toggle('hidden', !(a.enabled && a.running));
  $('p-api-url').value = a.url;
  $('p-api-token').value = a.token;
  $('p-api-example').textContent = `curl -H "Authorization: Bearer ${a.token}" ${a.url}/vms`;
}
$('btn-prefs').onclick = async () => {
  const p = loadPrefs();
  $('p-theme').value = p.theme; $('p-accent').value = p.accent; $('p-side').value = p.side; $('p-compact').checked = p.compact; $('p-quality').value = p.quality; setFpsControls(p.fps); $('p-autotest').checked = p.autotest !== false;
  $('p-error').textContent = '';
  try { showApi(await invoke('get_api')); } catch (err) { $('p-error').textContent = String(err); }
  try { showGateway(await invoke('get_gateway')); } catch (err) { $('p-error').textContent = String(err); }
  $('prefs-dialog').showModal();
};
function fpsFromControls() {
  const v = $('p-fps').value;
  if (v !== 'custom') return v;
  const n = Math.round(Number($('p-fps-custom').value));
  return n >= 1 && n <= 240 ? String(n) : '0';
}
function setFpsControls(f) {
  const preset = ['0', '24', '30', '45', '60', '90', '120'];
  $('p-fps').value = preset.includes(f) ? f : 'custom';
  $('p-fps-custom').value = preset.includes(f) ? '' : f;
  $('p-fps-custom').classList.toggle('hidden', $('p-fps').value !== 'custom');
}
for (const id of ['p-theme', 'p-accent', 'p-side', 'p-compact', 'p-quality', 'p-fps', 'p-fps-custom', 'p-autotest']) {
  $(id).onchange = () => {
    $('p-fps-custom').classList.toggle('hidden', $('p-fps').value !== 'custom');
    savePrefs({ theme: $('p-theme').value, accent: $('p-accent').value, side: $('p-side').value, compact: $('p-compact').checked, quality: $('p-quality').value, fps: fpsFromControls(), autotest: $('p-autotest').checked });
    applyScreenQuality();
  };
}
async function setApi(enabled, rotate = false) {
  $('p-error').textContent = '';
  try { showApi(await invoke('set_api', { enabled, rotate })); }
  catch (err) { $('p-error').textContent = String(err); $('p-api').checked = false; $('p-api-info').classList.add('hidden'); }
}
$('p-api').onchange = () => setApi($('p-api').checked);
$('p-api-rotate').onclick = () => setApi(true, true);
$('p-api-copy').onclick = async () => {
  try { await navigator.clipboard.writeText($('p-api-token').value); toast('Token copied'); }
  catch { $('p-api-token').select(); toast('Select the token and copy it with Ctrl+C'); }
};

// ---------- Remote access (this computer as gateway) ----------
function showGateway(g) {
  $('p-gw').checked = g.enabled && g.running;
  $('p-gw-bind').value = g.bind;
  $('p-gw-port').value = g.port;
  $('p-gw-info').classList.toggle('hidden', !g.code);
  $('p-gw-code').value = g.code ?? '';
}
async function setGateway(enabled, rotate = false) {
  $('p-error').textContent = '';
  try {
    showGateway(await invoke('set_gateway', { enabled, bind: $('p-gw-bind').value.trim(), port: +$('p-gw-port').value, rotate }));
  } catch (err) { $('p-error').textContent = String(err); $('p-gw').checked = false; $('p-gw-info').classList.add('hidden'); }
}
$('p-gw').onchange = () => setGateway($('p-gw').checked);
$('p-gw-rotate').onclick = () => setGateway(true, true);
$('p-gw-copy').onclick = async () => {
  try { await navigator.clipboard.writeText($('p-gw-code').value); toast('Pairing code copied'); }
  catch { $('p-gw-code').select(); toast('Select the code and copy it with Ctrl+C'); }
};

// ---------- Remote computers (this computer as client) ----------
async function renderRemotes() {
  $('r-hosts').replaceChildren();
  const list = await invoke('remotes_list').catch(() => []);
  if (!list.length) { $('r-hosts').innerHTML = '<p class="muted small">No remote computers yet.</p>'; return; }
  for (const h of list) {
    const box = document.createElement('div');
    box.className = 'card';
    box.style.marginBottom = '10px';
    const head = document.createElement('div');
    head.className = 'row';
    head.style.justifyContent = 'space-between';
    head.append(Object.assign(document.createElement('strong'), { textContent: `${h.name}` }), Object.assign(document.createElement('span'), { className: 'muted small', textContent: `${h.host}:${h.port}` }));
    const del = Object.assign(document.createElement('button'), { type: 'button', className: 'mini danger', textContent: 'Unpair' });
    del.onclick = async () => { await invoke('remote_remove', { name: h.name }).catch((e) => toast(String(e), true)); renderRemotes(); };
    head.append(del);
    const ul = document.createElement('ul');
    ul.className = 'plain-list';
    ul.innerHTML = '<li class="muted">Loading VMs…</li>';
    box.append(head, ul);
    $('r-hosts').append(box);
    loadRemoteVms(h.name, ul);
  }
}
async function loadRemoteVms(name, ul) {
  let vms;
  try { vms = await invoke('remote_call', { name, method: 'GET', path: '/v1/vms' }); }
  catch (e) { ul.innerHTML = ''; ul.append(Object.assign(document.createElement('li'), { className: 'muted', textContent: `Not reachable: ${e}` })); return; }
  ul.replaceChildren(...vms.map((vm) => {
    const li = document.createElement('li');
    li.append(Object.assign(document.createElement('span'), { className: `dot ${vm.running ? 'on' : ''}` }), Object.assign(document.createElement('span'), { textContent: vm.name, style: 'flex:1' }));
    const act = (label, path, cls = 'mini') => {
      const b = Object.assign(document.createElement('button'), { type: 'button', className: cls, textContent: label });
      b.onclick = async () => {
        try { await invoke('remote_call', { name, method: 'POST', path: `/v1/vms/${encodeURIComponent(vm.id)}/${path}` }); setTimeout(() => loadRemoteVms(name, ul), 1500); }
        catch (e) { toast(String(e), true); }
      };
      return b;
    };
    if (vm.running) {
      const scr = Object.assign(document.createElement('button'), { type: 'button', className: 'mini primary', textContent: 'Screen' });
      scr.onclick = () => openRemoteScreen(name, vm);
      li.append(scr, act('Shut down', 'stop'));
    } else {
      li.append(act('Start', 'start', 'mini primary'));
    }
    return li;
  }));
}
async function openRemoteScreen(name, vm) {
  const W = window.__TAURI__?.webviewWindow?.WebviewWindow;
  if (!W) { toast('Opening a separate window does not work in this version.', true); return; }
  const label = `scherm-r${String(name + vm.id).replace(/[^a-zA-Z0-9]/g, '')}`;
  new W(label, {
    url: `scherm.html?remote=${encodeURIComponent(name)}&vm=${encodeURIComponent(vm.id)}&n=1`,
    title: `${vm.name} on ${name}`,
    width: 1100, height: 660, minWidth: 480, minHeight: 300,
  });
}
$('btn-remote').onclick = () => { $('r-error').textContent = ''; renderRemotes(); $('remote-dialog').showModal(); };
$('r-add').onclick = async () => {
  $('r-error').textContent = '';
  try {
    await busy('Connecting…', invoke('remote_add', { code: $('r-code').value.trim(), name: $('r-name').value.trim() }));
    $('r-code').value = ''; $('r-name').value = '';
    renderRemotes();
  } catch (e) { $('r-error').textContent = String(e); }
};

// ---------- Test start after import ----------
async function runTestStart(vm) {
  // On by default; can be turned off in Preferences. The VM itself stays unchanged.
  if (loadPrefs().autotest === false) return;
  let r;
  try { r = await busy('Test start… (the VM runs briefly on a throwaway copy)', invoke('test_start_vm', { id: vm.id })); }
  catch (err) { toast(String(err), true); return; }
  $('ts-message').textContent = r.message + (r.accelerator ? ` (accelerator: ${r.accelerator})` : '');
  $('ts-log').hidden = !r.log_tail;
  $('ts-log').textContent = r.log_tail;
  $('ts-error').textContent = '';
  const box = $('ts-recipes');
  box.innerHTML = '';
  for (const rec of r.recipes) {
    const b = document.createElement('button');
    b.type = 'button';
    b.textContent = rec.title;
    b.title = rec.why;
    b.onclick = async () => {
      try {
        await busy('Adjusting setting…', invoke('apply_recipe', { id: vm.id, change: rec.change }));
        toast('Adjusted. You can undo this under Settings.');
        refresh();
        $('ts-dialog').close();
      } catch (err) { $('ts-error').textContent = String(err); }
    };
    const why = document.createElement('p');
    why.className = 'muted small';
    why.textContent = rec.why;
    box.append(b, why);
  }
  $('ts-dialog').showModal();
}

// ---------- Export ----------
const EXT = { vmdk: 'vmdk', vdi: 'vdi', vhdx: 'vhdx', vhd: 'vhd', qcow2: 'qcow2', raw: 'img' };
$('t-export').onclick = () => { $('e-error').textContent = ''; $('export-dialog').showModal(); };
$('export-form').onsubmit = async (e) => {
  e.preventDefault();
  const format = $('e-format').value;
  if (!T.dialog?.save) { $('e-error').textContent = 'Save dialog not available'; return; }
  const dest = await T.dialog.save({ defaultPath: `${selected}.${EXT[format]}`, filters: [{ name: format.toUpperCase(), extensions: [EXT[format]] }] });
  if (!dest) return;
  const password = await vmPassword(current(), 'Note: the export is not encrypted (other hypervisors cannot read that).');
  if (password === undefined) return;
  try {
    await busy('Exporting…', invoke('export_vm', { id: selected, format, dest, password }));
    $('export-dialog').close();
    toast(`Exported to ${dest}`);
  } catch (err) {
    $('e-error').textContent = String(err);
  }
};

// ---------- Check disk ----------
$('t-check').onclick = async () => {
  let r;
  const password = await vmPassword(current());
  if (password === undefined) return;
  try { r = await busy('Checking disk…', call('check_disk', { id: selected, repair: false, password })); } catch { return; }
  if (r.ok) { toast(r.message); return; }
  if (await confirmBox(`${r.message}\n\nRepair now? (If in doubt, make an export as a backup first.)`)) {
    const fixed = await busy('Repairing disk…', call('check_disk', { id: selected, repair: true, password }));
    toast(fixed.message, !fixed.ok);
  }
};

// ---------- Screen in the app (noVNC) + clipboard ----------
let rfb = null;
let rfbKey = null; // "<vm-id>:<ws-port>"

function updateScreen(vm) {
  const vnc = vm?.running ? vm.runtime?.vnc : null;
  $('screen-card').classList.toggle('hidden', !vnc);
  const key = vnc ? `${vm.id}:${vnc.ws_port}` : null;
  if (key === rfbKey) return;
  if (rfb) { try { rfb.disconnect(); } catch { /* already closed */ } }
  rfb = null;
  rfbKey = key;
  $('screen').replaceChildren();
  updateExtraScreens(null, null);
  if (seamless.vm && seamless.vm !== vm?.id) seamlessStop();
  if (full.vm && full.vm !== vm?.id) fullStop();
  if (!vnc) { if (seamless.vm) seamlessStop(); if (full.vm) fullStop(); return; }

  $('screen-status').textContent = 'Connecting…';
  rfb = new RFB($('screen'), `ws://127.0.0.1:${vnc.ws_port}`, { credentials: { password: vnc.password } });
  rfb.scaleViewport = true;
  applyScreenQuality();
  meterAttach();
  // Let the resolution of the VM follow the window (SetDesktopSize).
  // Never during Seamless: then the VM follows your work area, and the (shrunk)
  // main window would otherwise make the VM small while you work in it (F55).
  rfb.resizeSession = !!vm.auto_resize && !full.vm;
  roundGuestSize(rfb, vm);
  rfb.focusOnClick = true;
  rfb.addEventListener('connect', () => { $('screen-status').textContent = 'Connected'; if (full.vm) fullMatchScreen(); else refitScreen(); });
  rfb.addEventListener('disconnect', () => {
    $('screen-status').textContent = 'Connection lost';
    if (rfbKey === key) { rfb = null; rfbKey = null; }
  });
  rfb.addEventListener('credentialsrequired', () => rfb.sendCredentials({ password: vnc.password }));
  updateExtraScreens(vm, vnc);
  rfb.addEventListener('clipboard', (e) => {
    $('clip-text').value = e.detail.text;
    // Automatically to the clipboard of your own PC (only if shared clipboard is on).
    if (current()?.clipboard) hostClip(e.detail.text);
    else $('clip-panel').classList.remove('hidden');
  });
}
// ---------- Tear off windows (seamless) ----------
// The VM stays in the YorVM screen. You tear one program window out of it:
// that becomes its own window on your desktop, which you can move freely. It shows
// the part of the VM screen where that window is. Close it (or click Send back),
// and it is only in the VM again.
// The agent in the VM reports where the windows are.
const seamless = { vm: null, timer: null, wins: new Map(), busy: false, known: new Set(), lastIds: new Set() };
// Why YorVM does not get windows from the VM: Windows and Linux have a
// different cause (Linux: only an X11 session reports windows, F60).
function noWindowsMsg(vm) {
  if (vm && !vm.windows_guest) {
    return 'Seamless and Tear off window only work in Linux in an X11 session. GNOME in Ubuntu 25.10 and newer runs only on Wayland. Install an X11 desktop in the VM (sudo apt install xfce4), restart, and choose "Xfce Session" at the login screen via the gear icon. Explanation: docs/LINUX-GUEST.md.';
  }
  return 'YorVM does not receive windows from the VM. Run "Controleer YorVM.cmd" in the VM to see what is missing.';
}
function seamlessLabel(vmId, id) {
  return `scherm-sw${String(vmId).replace(/[^a-zA-Z0-9]/g, '')}-${id}`;
}
async function seamlessWindows(vmId) {
  let st;
  try { st = await invoke('seamless_state', { id: vmId }); } catch { st = { active: false, windows: [] }; }
  for (const g of st.windows) g.title = g.t ?? g.title ?? '';
  if (st.active) seamless.lastIds = new Set(st.windows.map((g) => g.id));
  return st;
}
// Only real program windows: with a title, not the taskbar of the VM.
function pullable(g) {
  return g.title && !g.p && !g.o && !/^(Taakbalk|Taskbar|Program Manager)$/i.test(g.title) && g.w >= 80 && g.h >= 60;
}
// Dialogs (Open, Save) and menus of a torn-off program belong with it: its own
// window of the program, or a window without a title that lies over the program
// (menu, list box).
// A window without a title and without an owner only counts if it appeared only after
// the tear-off and is not larger than the program: Windows always has invisible untitled
// windows (e.g. over the whole screen) that would otherwise sit as a big window over YorVM
// and catch the clicks (F54).
function belongsTo(g, parents) {
  if (g.o && parents.has(g.o)) return g.o;
  if (g.o || g.title || seamless.known.has(g.id)) return null;
  for (const [id, pg] of parents) {
    if (g.w * g.h > pg.w * pg.h) continue;
    if (g.x < pg.x + pg.w && g.x + g.w > pg.x && g.y < pg.y + pg.h && g.y + g.h > pg.y) return id;
  }
  return null;
}
async function seamlessTick() {
  if (seamless.busy || !seamless.vm) return;
  seamless.busy = true;
  try {
    const vmId = seamless.vm;
    const st = await seamlessWindows(vmId);
    if (seamless.vm !== vmId) return;
    const T = window.__TAURI__;
    const { LogicalSize, LogicalPosition } = T?.dpi ?? {};
    const byId = new Map(st.windows.map((g) => [g.id, g]));
    // Update the main (torn-off) windows.
    for (const [id, o] of seamless.wins) {
      if (o.parent) continue;
      const g = byId.get(id);
      // Only close once the window has been gone for 1.5 s: a single list without
      // the window (e.g. briefly too many windows in the VM) must not close it (F56).
      if (!g) {
        if (st.active) {
          o.missing ??= Date.now();
          if (Date.now() - o.missing > 1500) { o.w.close().catch(() => {}); seamless.wins.delete(id); }
        }
        continue;
      }
      o.missing = null;
      if (o.g.x !== g.x || o.g.y !== g.y) T.event.emitTo(seamlessLabel(vmId, id), 'seamless-pos', { x: g.x, y: g.y }).catch(() => {});
      if (o.g.w !== g.w || o.g.h !== g.h) o.w.setSize(new LogicalSize(g.w, g.h)).catch(() => {});
      if (o.g.title !== g.title) o.w.setTitle(g.title).catch(() => {});
      o.g = g;
      try { const f = await o.w.scaleFactor(); const p = await o.w.outerPosition(); o.host = { x: p.x / f, y: p.y / f }; } catch { /* window gone */ }
    }
    const parents = new Map([...seamless.wins].filter(([, o]) => !o.parent).map(([id, o]) => [id, o.g]));
    // Dialogs and menus: show them too, at the same place relative to the program.
    const W = T?.webviewWindow?.WebviewWindow;
    const want = new Set();
    for (const g of st.windows) {
      if (parents.has(g.id)) continue;
      const pid = belongsTo(g, parents);
      if (!pid) continue;
      const par = seamless.wins.get(pid);
      if (!par?.host) continue;
      want.add(g.id);
      const hx = Math.round(par.host.x + g.x - par.g.x), hy = Math.round(par.host.y + g.y - par.g.y);
      const o = seamless.wins.get(g.id);
      if (!o) {
        const w = new W(seamlessLabel(vmId, g.id), {
          url: `seamless.html?vm=${encodeURIComponent(vmId)}&x=${g.x}&y=${g.y}&c=1&t=${encodeURIComponent(g.title || 'VM')}`,
          title: g.title || 'VM', x: hx, y: hy, width: g.w, height: g.h,
          decorations: false, resizable: false, shadow: false, skipTaskbar: true, focus: !!g.title,
        });
        w.once('tauri://destroyed', () => seamless.wins.delete(g.id));
        seamless.wins.set(g.id, { w, g, parent: pid, hx, hy });
        continue;
      }
      if (o.g.x !== g.x || o.g.y !== g.y) T.event.emitTo(seamlessLabel(vmId, g.id), 'seamless-pos', { x: g.x, y: g.y }).catch(() => {});
      if (o.g.w !== g.w || o.g.h !== g.h) o.w.setSize(new LogicalSize(g.w, g.h)).catch(() => {});
      if (o.hx !== hx || o.hy !== hy) { o.w.setPosition(new LogicalPosition(hx, hy)).catch(() => {}); o.hx = hx; o.hy = hy; }
      o.g = g;
    }
    for (const [id, o] of seamless.wins) {
      if (o.parent && (!want.has(id) || !seamless.wins.has(o.parent))) { o.w.close().catch(() => {}); seamless.wins.delete(id); }
    }
    await seamlessDropBack();
    if (![...seamless.wins.values()].some((o) => !o.parent)) seamlessStop();
  } finally { seamless.busy = false; }
}
// Back into the VM: if you drag a torn-off window from outside the VM screen
// onto the VM screen in YorVM and release it there, it goes back. Hovering over YorVM
// does nothing: only a drag movement counts.
async function seamlessDropBack() {
  const me = window.__TAURI__?.window?.getCurrentWindow?.();
  const el = $('screen');
  if (!me || !el || !el.offsetParent) return;
  let f, origin;
  try { f = await me.scaleFactor(); origin = await me.innerPosition(); if (await me.isMinimized()) return; } catch { return; }
  const r = el.getBoundingClientRect();
  const box = { l: origin.x + r.left * f, t: origin.y + r.top * f, r: origin.x + r.right * f, b: origin.y + r.bottom * f };
  for (const [id, o] of seamless.wins) {
    if (o.parent) continue;
    let p, sz;
    try { p = await o.w.outerPosition(); sz = await o.w.outerSize(); } catch { continue; }
    const cx = p.x + sz.width / 2, ty = p.y + 12 * f; // middle of the title bar
    const inside = cx > box.l && cx < box.r && ty > box.t && ty < box.b;
    const pos = `${p.x},${p.y}`;
    if (o.lastPos === undefined || Date.now() - (o.born || 0) < 1500) { o.lastPos = pos; o.restInside = undefined; continue; }
    if (pos !== o.lastPos) {
      if (!o.drag) o.drag = { from: o.restInside, at: Date.now() };
      o.drag.at = Date.now();
    } else if (!o.drag) {
      o.restInside = inside; // standing still: a next drag starts here
    } else if (Date.now() - o.drag.at > 300) {
      // Dragging stopped: inside the VM screen and started outside = send back.
      const back = inside && o.drag.from === false;
      o.drag = null;
      o.restInside = inside;
      if (back) {
        o.w.close().catch(() => {});
        seamless.wins.delete(id);
        toast(`"${o.g.title}" is only in the VM again.`);
      }
    }
    o.lastPos = pos;
  }
}
function seamlessPull(vmId, g) {
  const W = window.__TAURI__?.webviewWindow?.WebviewWindow;
  if (!W) { toast('Tear off window does not work in this version.', true); return; }
  if (full.vm) fullStop();
  if (seamless.vm && seamless.vm !== vmId) seamlessStop(false);
  if (seamless.wins.has(g.id)) { seamless.wins.get(g.id).w.setFocus().catch(() => {}); return; }
  const label = seamlessLabel(vmId, g.id);
  // Without its own border: the title bar and buttons you see are those of the
  // program in the VM itself, and they work that way too (closing closes the program,
  // maximising fills the VM screen). Dragging on that title bar moves the
  // window on your own desktop (see seamless.js).
  const w = new W(label, {
    url: `seamless.html?vm=${encodeURIComponent(vmId)}&x=${g.x}&y=${g.y}&t=${encodeURIComponent(g.title)}`,
    title: g.title, width: g.w, height: g.h, resizable: false, decorations: false, visible: false,
  });
  // Place it somewhere outside YorVM (another screen or next to it); if there is
  // no room, YorVM steps aside itself so the window really stands loose on your desktop.
  w.once('tauri://created', async () => {
    let free = true;
    try { free = await invoke('seamless_place', { source: 'main', target: label, w: g.w, h: g.h }); } catch { /* default place */ }
    await w.show().catch(() => {});
    w.setFocus().catch(() => {});
    if (!free) window.__TAURI__?.window?.getCurrentWindow?.().minimize().catch(() => {});
  });
  w.once('tauri://destroyed', () => { seamless.wins.delete(g.id); updateSeamlessButton(); });
  w.once('tauri://error', (e) => toast(`Tear off window failed: ${e.payload}`, true));
  seamless.wins.set(g.id, { w, g, born: Date.now() });
  // Windows that already existed when the first one was torn off are not menus or
  // dialogs of the program.
  if (![...seamless.wins.values()].some((o) => !o.parent && o.g.id !== g.id)) seamless.known = new Set([...seamless.lastIds].filter((id) => id !== g.id));
  seamless.vm = vmId;
  if (!seamless.timer) seamless.timer = setInterval(seamlessTick, 50);
  updateSeamlessButton();
}
function updateSeamlessButton() {
  const n = [...seamless.wins.values()].filter((o) => !o.parent).length;
  $('s-seamless').classList.toggle('on', n > 0);
  $('s-seamless').textContent = n ? `Tear off window (${n})` : 'Tear off window';
}
// Send all torn-off windows back.
function seamlessStop(reconnect = true) {
  clearInterval(seamless.timer);
  seamless.timer = null;
  for (const o of seamless.wins.values()) o.w.close().catch(() => {});
  seamless.wins.clear();
  seamless.vm = null;
  updateSeamlessButton();
  if (reconnect) reconnectScreen();
}
// Reconnect the screen in the app (after tearing off or seamless), so that the image,
// mouse and resolution are definitely from this window again.
function reconnectScreen() {
  releaseCapture();
  const vm = current();
  if (rfb && vm?.running) {
    try { rfb.disconnect(); } catch { /* already closed */ }
    rfb = null; rfbKey = null;
    setTimeout(() => { if (current()?.id === vm.id) updateScreen(current()); }, 300);
  }
}
$('s-seamless').onclick = async () => {
  const vm = current();
  if (!vm?.running) return;
  const st = await seamlessWindows(vm.id);
  const list = $('pull-list');
  list.replaceChildren();
  if (!st.active) {
    list.append(Object.assign(document.createElement('p'), { className: 'muted', textContent: noWindowsMsg(vm) }));
  } else {
    const wins = st.windows.filter(pullable);
    if (!wins.length) list.append(Object.assign(document.createElement('p'), { className: 'muted', textContent: 'No program window is open in the VM.' }));
    for (const g of wins) {
      const out = seamless.wins.has(g.id);
      const row = document.createElement('div');
      row.className = 'row pull-row';
      row.append(Object.assign(document.createElement('span'), { textContent: g.title, className: 'grow' }));
      const b = Object.assign(document.createElement('button'), { type: 'button', className: out ? 'mini' : 'mini primary', textContent: out ? 'Send back' : 'Tear off' });
      b.onclick = () => {
        if (out) { seamless.wins.get(g.id)?.w.close().catch(() => {}); } else { seamlessPull(vm.id, g); }
        $('pull-dialog').close();
      };
      row.append(b);
      list.append(row);
    }
  }
  $('pull-all-back').hidden = ![...seamless.wins.values()].some((o) => !o.parent);
  $('pull-dialog').showModal();
};
$('pull-all-back')?.addEventListener('click', () => { seamlessStop(); $('pull-dialog').close(); });
$('pull-close')?.addEventListener('click', () => $('pull-dialog').close());

// ---------- Seamless (whole VM, like VirtualBox) ----------
// The desktop of the VM disappears: all windows of the VM (and the taskbar of the
// VM) are between your own windows. Structure: ONE window over your work area with the
// whole VM screen at true size, and Windows cuts that window out in the shape of the VM
// windows (SetWindowRgn). Outside that shape the window does not exist: there you see and
// click your own desktop.
// Image and shape are in the same window and the same coordinate system:
// nothing can shift against each other and the mouse matches automatically.
const full = { vm: null, timer: null, overlay: null, label: null, key: null, busy: false, seen: false, started: 0 };
function fullLabel(vmId) { return `scherm-seamless${String(vmId).replace(/[^a-zA-Z0-9]/g, '')}`; }
// The VM gets the size of your work area (screen without your own taskbar),
// so its taskbar sits just above yours.
function fullMatchScreen() {
  if (!rfb || !full.size) return;
  const [w, h] = full.size;
  rfb.resizeSession = false;
  if (!rfb._supportsSetDesktopSize) return;
  rfb._pendingRemoteResize = false;
  rfb._lastResize = 0;
  const orig = rfb._screenSize;
  rfb._screenSize = () => ({ w, h });
  rfb._resizeSession = true;
  try { rfb._requestRemoteResize(); } finally { rfb._screenSize = orig; rfb._resizeSession = false; }
}
async function fullStart() {
  const vm = current();
  if (!vm?.running) return;
  const W = window.__TAURI__?.webviewWindow?.WebviewWindow;
  if (!W) { toast('Seamless does not work in this version.', true); return; }
  if (seamless.vm) seamlessStop(false); // send torn-off windows back first
  Object.assign(full, { vm: vm.id, label: fullLabel(vm.id), key: null, seen: false, started: Date.now() });
  $('s-full-seamless').classList.add('on');
  $('screen-card').classList.add('seamless-on');
  full.size = null;
  full.overlay = new W(full.label, {
    url: `seamless.html?vm=${encodeURIComponent(vm.id)}&vol=1&t=${encodeURIComponent(vm.name + ' (seamless)')}`,
    title: `${vm.name} (seamless)`, width: 800, height: 600,
    decorations: false, resizable: false, shadow: false, visible: false,
  });
  const vmId = vm.id;
  full.created = false;
  // The core calculates the position and size (physical pixels of the screen on which
  // YorVM stands); the VM gets the logical size of that work area.
  full.overlay.once('tauri://created', async () => {
    try { full.size = await invoke('seamless_cover', { source: 'main', target: full.label }); } catch { full.size = null; }
    if (full.vm !== vmId) return;
    if (!full.size) { toast('Seamless could not determine the screen.', true); fullStop(); return; }
    fullMatchScreen();
    setTimeout(fullMatchScreen, 1500);
    full.created = true;
  });
  full.overlay.once('tauri://destroyed', () => { if (full.vm === vmId) fullStop(); });
  full.overlay.once('tauri://error', (e) => { toast(`Seamless could not start: ${e.payload}`, true); fullStop(); });
  full.timer = setInterval(fullTick, 33);
}
async function fullTick() {
  if (full.busy || !full.vm || !full.created) return;
  full.busy = true;
  try {
    const vmId = full.vm;
    const st = await seamlessWindows(vmId);
    if (full.vm !== vmId) return;
    if (!st.active) {
      if (!full.seen && Date.now() - full.started > 5000) {
        fullStop();
        toast(noWindowsMsg(vms.find((v) => v.id === vmId)), true);
      }
      return;
    }
    const rects = st.windows.map((g) => [g.x, g.y, g.w, g.h]);
    const key = JSON.stringify(rects);
    if (key === full.key) return;
    let ok = false;
    try { ok = await invoke('set_window_region', { label: full.label, rects }); } catch { ok = false; }
    if (!ok) {
      fullStop();
      toast('Seamless only works when YorVM runs on Windows. Use "Tear off window" here.', true);
      return;
    }
    if (!full.seen) {
      full.seen = true;
      full.overlay?.show().catch(() => {});
      toast('Seamless is on. To turn it off: open YorVM from the taskbar and click Seamless off.');
      setTimeout(() => window.__TAURI__?.window?.getCurrentWindow?.().minimize().catch(() => {}), 400);
    }
    full.key = key;
  } finally { full.busy = false; }
}
function fullStop() {
  if (!full.vm) return;
  clearInterval(full.timer);
  const ov = full.overlay;
  Object.assign(full, { vm: null, timer: null, overlay: null, key: null });
  ov?.close().catch(() => {});
  $('s-full-seamless').classList.remove('on');
  $('screen-card').classList.remove('seamless-on');
  // Reconnect the screen in the app: the resolution then follows the box again.
  reconnectScreen();
}
$('s-full-seamless').onclick = () => (full.vm ? fullStop() : fullStart());
$('seamless-off')?.addEventListener('click', () => fullStop());

// ---------- Extra screens (screen 2 and up) ----------
// Each extra screen has its own VNC server in QEMU (its own output of the
// virtio GPU). In the app they stand next to each other below the first screen; with
// "Separate window" the screen opens in a separate window, which you can drag to another
// monitor. If you close that window, the screen comes back into the app.
const extraTiles = new Map(); // number -> { rfb, el }
let extraVm = null;
const detached = new Map(); // "<vm-id>:<number>" -> window

function screenLabel(vmId, n) {
  return `scherm-${String(vmId).replace(/[^a-zA-Z0-9]/g, '')}-${n}`;
}
function connectExtra(tile, port, password, vm) {
  const r = new RFB(tile.querySelector('.extra-view'), `ws://127.0.0.1:${port}`, { credentials: { password } });
  r.scaleViewport = true;
  r.resizeSession = !!vm.auto_resize;
  roundGuestSize(r, vm);
  r.focusOnClick = true;
  const q = QUALITY[loadPrefs().quality] ?? QUALITY.sharp;
  r.qualityLevel = q.q;
  r.compressionLevel = q.c;
  r.addEventListener('credentialsrequired', () => r.sendCredentials({ password }));
  return r;
}
function updateExtraScreens(vm, vnc) {
  const ports = vnc?.extra_ws_ports ?? [];
  const sameVm = vm && extraVm === vm.id;
  if (!sameVm) {
    for (const t of extraTiles.values()) { try { t.rfb?.disconnect(); } catch { /* already closed */ } }
    extraTiles.clear();
    $('extra-screens').replaceChildren();
    fitScreens();
    extraVm = vm?.id ?? null;
  }
  if (!vm) return;
  ports.forEach((port, i) => {
    const n = i + 2;
    if (extraTiles.has(n)) return;
    const el = document.createElement('div');
    el.className = 'extra-tile';
    el.innerHTML = `<div class="extra-bar"><span class="muted small">Screen ${n}</span><span class="row"><select class="mini" data-act="mode" title="Like a real PC with several monitors. Works in a graphical desktop with the YorVM helper tools in the VM (installeer-linux.sh); in a text console all screens show the same."><option value="extend">Extend</option><option value="mirror">Duplicate</option><option value="off">Off</option></select><button class="mini" data-act="detach">Separate window</button></span></div><div class="extra-view screen"></div><div class="extra-away muted small hidden">Screen ${n} is in a separate window. <button class="mini" data-act="attach">Bring back</button></div>`;
    $('extra-screens').append(el);
    const tile = { el, rfb: null };
    extraTiles.set(n, tile);
    const key = `${vm.id}:${n}`;
    const show = (inApp) => {
      el.querySelector('.extra-view').classList.toggle('hidden', !inApp);
      el.querySelector('.extra-away').classList.toggle('hidden', inApp);
      el.classList.toggle('away', !inApp);
      el.querySelector('[data-act=detach]').classList.toggle('hidden', !inApp);
      if (inApp && !tile.rfb) tile.rfb = connectExtra(el, port, vnc.password, vm);
      if (!inApp && tile.rfb) { try { tile.rfb.disconnect(); } catch { /* already closed */ } tile.rfb = null; el.querySelector('.extra-view').replaceChildren(); }
      fitScreens();
    };
    const sel = el.querySelector('[data-act=mode]');
    sel.value = vm.screen_modes?.[n - 2] ?? 'extend';
    sel.onchange = async () => {
      try {
        const updated = await invoke('set_screen_mode', { id: vm.id, screen: n, mode: sel.value });
        vm.screen_modes = updated.screen_modes;
        const what = { extend: 'own desktop (extended)', mirror: 'same as screen 1', off: 'off' }[sel.value];
        toast(`Screen ${n}: ${what}.`);
      } catch (e) { toast(String(e), true); sel.value = vm.screen_modes?.[n - 2] ?? 'extend'; }
    };
    el.querySelector('[data-act=detach]').onclick = () => openScreenWindow(vm, n, () => show(true)).then((ok) => { if (ok) show(false); });
    el.querySelector('[data-act=attach]').onclick = () => { try { detached.get(key)?.close(); } catch { /* already closed */ } };
    show(!detached.has(key));
  });
}
// All screens in the app must be visible without scrolling: with extra
// screens in the app they stand next to each other and become smaller.
function fitScreens() {
  const inApp = [...extraTiles.values()].filter((t) => t.rfb).length;
  const row = $('screens-row');
  // 2 screens next to each other, 3 or 4 in a square (2 x 2).
  const n = inApp + 1;
  const cols = n <= 2 ? n : 2;
  const rows = Math.ceil(n / cols);
  row.classList.toggle('multi', inApp > 0);
  row.style.gridTemplateColumns = inApp > 0 ? `repeat(${cols}, minmax(0, 1fr))` : '';
  row.style.setProperty('--rows', String(rows));
  // With 3 screens: screen 1 large across the full width, the other two small below.
  const tiles = [...extraTiles.values()].filter((t) => t.rfb).map((t) => t.el);
  const cells = [$('screen'), ...tiles];
  cells.forEach((c) => { c.style.gridColumn = ''; });
  if (n === 3) cells[0].style.gridColumn = '1 / -1';
}
async function openScreenWindow(vm, n, onClose) {
  const W = window.__TAURI__?.webviewWindow?.WebviewWindow;
  if (!W) { toast('Opening a separate window does not work in this version.'); return false; }
  const key = `${vm.id}:${n}`;
  const label = screenLabel(vm.id, n);
  const w = new W(label, {
    url: `scherm.html?vm=${encodeURIComponent(vm.id)}&n=${n}`,
    title: `${vm.name} · screen ${n}`,
    width: 1100, height: 660, minWidth: 480, minHeight: 300,
  });
  w.once('tauri://error', (e) => { detached.delete(key); onClose(); toast(`Opening the window failed: ${e.payload ?? e}`); });
  w.once('tauri://destroyed', () => { detached.delete(key); onClose(); });
  detached.set(key, w);
  return true;
}

// Keep the clipboard in sync automatically: VM -> PC as soon as you copy in the VM,
// PC -> VM as soon as you go to the VM screen (focus), so pasting just works.
let lastClip = '';
let hostSeen = null; // last text on the PC clipboard that we already know (read or written ourselves)
async function hostClip(text) {
  if (!text || text === lastClip) return;
  lastClip = text;
  hostSeen = text; // we wrote this to the PC clipboard ourselves: so a later copy of other text counts as new
  try { await navigator.clipboard.writeText(text); }
  catch { $('clip-panel').classList.remove('hidden'); } // no access: the field stays as a fallback
}
async function pushHostClip() {
  const vm = current();
  if (!rfb || !vm?.clipboard) return;
  try {
    const text = await navigator.clipboard.readText();
    if (text === hostSeen) return; // PC clipboard has not changed: overwrite nothing (also not manually sent text)
    hostSeen = text;
    if (text && text !== lastClip) { lastClip = text; rfb.clipboardPasteFrom(text); }
  } catch { /* no access to the PC clipboard: the manual field keeps working */ }
}
$('screen').addEventListener('mouseenter', pushHostClip);
$('screen').addEventListener('focusin', pushHostClip);
window.addEventListener('focus', pushHostClip);
// Image profile: locally bandwidth is no problem, so we choose between low CPU/delay
// (fast) and maximum sharpness (sharp).
const QUALITY = {
  fast: { q: 3, c: 0 },
  balanced: { q: 6, c: 1 },
  sharp: { q: 9, c: 2 },
};
// A profile without compression (Raw) was tested on 13 Nov 2026 and was slower: see docs/VLOEIEND-BEELD.md.
// Fixing the frame rate: noVNC asks for the next image after each image. By sending that
// request on a fixed pace (e.g. every 33 ms for 30 fps) you get an even tempo instead of peaks and dips.
// It cannot go faster than the VM draws itself: a setting of 60 gives 60 if the VM manages it.
let fpsCap = 0;
// We leave the request rhythm to noVNC (the next one right after each image): that gets
// the VM as fast as it delivers. Only the DRAWING is put on a fixed grid. Our own request
// clock turned out to slow down the VM side (QEMU) (measured: 45 fps became 22 fps).
let drawPending = null;
let rafId = 0;
function stopTicker() { cancelAnimationFrame(rafId); rafId = 0; }
// The clock is requestAnimationFrame (runs in step with the screen). setTimeout is too
// coarse on Windows (about 15 ms steps) and gave a wobbly tempo.
function startTicker() {
  stopTicker();
  if (!fpsCap) {
    if (drawPending) { const f = drawPending; drawPending = null; f(); }
    return;
  }
  let nextDraw = 0;
  let lastT = 0;
  let period = 1000 / 60; // measured time between two screen frames from the PC (60, 120, 144 Hz ...)
  const loop = (t) => {
    if (!fpsCap) return;
    const iv = 1000 / fpsCap;
    const d = t - lastT;
    if (lastT && d > 0 && d < 100) period += (d - period) * 0.1;
    lastT = t;
    // Draw on the grid of the target; after a standstill, realign (no catch-up burst).
    // Tolerance of half a screen frame: the screen moment closest to the grid counts.
    // With 1 ms tolerance a moment that came just too early was dropped, and that
    // cost an image every time (measured: 27 instead of 30 fps).
    if (drawPending && t >= nextDraw - period / 2) {
      const f = drawPending; drawPending = null; f();
      nextDraw = nextDraw + iv < t - iv ? t + iv : nextDraw + iv;
    }
    rafId = requestAnimationFrame(loop);
  };
  rafId = requestAnimationFrame(loop);
}
function applyScreenQuality() {
  const wasCap = fpsCap;
  fpsCap = Number(loadPrefs().fps) || 0;
  if (fpsCap !== wasCap || (fpsCap && !rafId)) startTicker();
  if (!rfb) return;
  const pr = QUALITY[loadPrefs().quality] ?? QUALITY.balanced;
  rfb.qualityLevel = pr.q;
  rfb.compressionLevel = pr.c;
}

// ---------- Measurement: fps, data per second and response time ----------
// Counts completed image updates (flips), received bytes and the time between
// a key or mouse click from you and the next new image.
const meter = { on: false, frames: 0, bytes: 0, busy: 0, lat: [], pending: 0, t0: 0, log: [], timer: null };
function median(a) { const b = [...a].sort((x, y) => x - y); return b.length ? b[Math.floor(b.length / 2)] : 0; }
function pct95(a) { const b = [...a].sort((x, y) => x - y); return b.length ? b[Math.min(b.length - 1, Math.floor(b.length * 0.95))] : 0; }
function meterAttach() {
  meter.frames = 0; meter.bytes = 0; meter.lat = []; meter.pending = 0;
  const d = rfb._display;
  const flip = d.flip.bind(d);
  d.flip = (fromQueue) => {
    // Only real images count. If noVNC still has work in its queue (e.g. a
    // JPEG still being unpacked), noVNC puts this flip in the queue and it comes past
    // again later with fromQueue. Without this check such an image was counted twice.
    if (fromQueue || !d.pending()) {
      meter.frames++;
      if (meter.pending) { meter.lat.push(performance.now() - meter.pending); meter.pending = 0; }
    }
    return flip(fromQueue);
  };
  // Draw at a fixed pace: after a hiccup the VM sometimes delivers several images at once.
  // We do not draw those in one burst but at the set tempo
  // (the latest state is always drawn, no image is lost).
  const counted = d.flip;
  drawPending = null;
  d.flip = (fromQueue) => {
    if (!fpsCap || fromQueue) return counted(fromQueue);
    drawPending = () => counted(); // the ticker draws this at the next grid point
  };
  const ws = rfb._sock?._websocket;
  if (ws) ws.addEventListener('message', (e) => { meter.bytes += e.data.byteLength ?? e.data.length ?? 0; });
  // JS load: time per second that noVNC spends on parsing, decoding and drawing.
  // Close to 100% = JavaScript is the brake; low = the brake is at QEMU or the transport.
  const h = rfb._sock?._eventHandlers;
  if (h?.message) {
    const handle = h.message;
    h.message = () => { const t = performance.now(); try { return handle(); } finally { meter.busy += performance.now() - t; } };
  }
}
for (const ev of ['keydown', 'mousedown']) {
  $('screen').addEventListener(ev, () => { if (meter.on && !meter.pending) meter.pending = performance.now(); }, true);
}
function meterTick() {
  const now = performance.now();
  const dt = (now - meter.t0) / 1000;
  const fps = meter.frames / dt;
  const mbs = meter.bytes / dt / 1048576;
  const lat = meter.lat.splice(0);
  const canvas = $('screen').querySelector('canvas');
  const js = Math.min(100, meter.busy / (dt * 10));
  const line = `${fps.toFixed(0)} fps · ${mbs.toFixed(2)} MB/s · JS ${js.toFixed(0)}% · response ${lat.length ? `${median(lat).toFixed(0)} ms (p95 ${pct95(lat).toFixed(0)})` : '-'} · ${canvas ? `${canvas.width}x${canvas.height}` : 'no image'} · profile ${loadPrefs().quality} · target ${fpsCap ? `${fpsCap} fps` : 'unlimited'}`;
  $('meter').textContent = line;
  meter.log.push(`${new Date().toLocaleTimeString('nl-BE', { timeZone: 'Europe/Brussels' })}  ${line}`);
  if (meter.log.length > 600) meter.log.shift();
  meter.frames = 0; meter.bytes = 0; meter.busy = 0; meter.t0 = now;
}
$('s-meter').onclick = () => {
  meter.on = !meter.on;
  $('meter').classList.toggle('hidden', !meter.on);
  clearInterval(meter.timer);
  if (meter.on) { meter.t0 = performance.now(); meter.frames = 0; meter.bytes = 0; meter.busy = 0; meter.timer = setInterval(meterTick, 1000); }
};
$('meter').onclick = async () => {
  try { await navigator.clipboard.writeText(meter.log.slice(-60).join('\n')); toast('Last 60 measurements copied'); }
  catch { toast('Copying failed', true); }
};

// Each change of the window size (or of the screen box) recalculates the scale and,
// if enabled, asks the VM for the new resolution.
let refitTimer = null;
function refitScreen() {
  if (full.vm) return; // during seamless the VM follows your work area
  clearTimeout(refitTimer);
  refitTimer = setTimeout(() => {
    if (!rfb) return;
    const vm = current();
    rfb.scaleViewport = true;
    if (vm?.auto_resize) { rfb.resizeSession = false; rfb.resizeSession = true; }
    showScreenSize();
  }, 250);
}
// Linux text console: a height that is not a multiple of the letter height (16)
// gives a half-cut bottom line (F59). That is why YorVM asks for a width in steps
// of 8 and a height in steps of 16 for a Linux VM.
// Windows VMs get exactly the size of the box.
function roundGuestSize(r, vm) {
  if (!r || vm?.windows_guest) return;
  const proto = Object.getPrototypeOf(r)._requestRemoteResize;
  r._requestRemoteResize = function () {
    if (full.vm) return proto.call(this); // seamless calculates itself
    const orig = this._screenSize;
    this._screenSize = () => {
      const sz = orig.call(this);
      return { w: Math.max(8, sz.w - (sz.w % 8)), h: Math.max(16, sz.h - (sz.h % 16)) };
    };
    try { return proto.call(this); } finally { this._screenSize = orig; delete this._screenSize; }
  };
}
function showScreenSize() {
  const box = $('screen');
  const canvas = box.querySelector('canvas');
  if (!rfb || !canvas || !$('screen-status').textContent.startsWith('Connected')) return;
  $('screen-status').textContent = `Connected · VM ${canvas.width}x${canvas.height} · box ${Math.round(box.clientWidth)}x${Math.round(box.clientHeight)}`;
}
new ResizeObserver(refitScreen).observe($('screen'));
window.addEventListener('resize', refitScreen);
document.addEventListener('fullscreenchange', refitScreen);
setInterval(showScreenSize, 1500);

$('s-clip').onclick = () => $('clip-panel').classList.toggle('hidden');
$('s-usb').onclick = async () => {
  const panel = $('usb-panel');
  panel.classList.toggle('hidden');
  if (panel.classList.contains('hidden')) return;
  const vm = current();
  const r = await call('host_usb');
  const attached = new Set(vm.usb_devices.map((d) => `${d.vendor_id}:${d.product_id}`));
  $('usb-live').replaceChildren(...(r.devices.length ? r.devices.map((d) => {
    const li = document.createElement('li');
    const cb = Object.assign(document.createElement('input'), { type: 'checkbox', checked: attached.has(`${d.vendor_id}:${d.product_id}`) });
    cb.onchange = async () => {
      try {
        await call('usb_live', { id: vm.id, vendorId: d.vendor_id, productId: d.product_id, attach: cb.checked },
          cb.checked ? `${d.name} → VM` : `${d.name} back to your computer`);
      } catch { cb.checked = !cb.checked; }
    };
    li.append(cb, Object.assign(document.createElement('span'), { textContent: `${d.name} (${hex4(d.vendor_id)}:${hex4(d.product_id)})` }));
    return li;
  }) : [Object.assign(document.createElement('li'), { className: 'muted', textContent: 'No USB devices found.' })]));
  if (!vm.runtime?.usb_host) toast('This QEMU build does not support USB passthrough', true);
};
$('clip-send').onclick = async () => {
  if (!rfb) return;
  lastClip = $('clip-text').value;
  try { hostSeen = await navigator.clipboard.readText(); } catch { /* no access */ }
  rfb.clipboardPasteFrom(lastClip);
  toast('Sent to the clipboard of the VM');
};
$('clip-copy').onclick = async () => {
  try { await navigator.clipboard.writeText($('clip-text').value); toast('Copied'); }
  catch { $('clip-text').select(); document.execCommand('copy'); toast('Copied'); }
};

// ---------- Shared folders: how to open them in the VM ----------
let sharesKey = null;
function renderShares(vm) {
  const shares = vm.running ? vm.runtime?.shares ?? [] : [];
  $('shares-card').classList.toggle('hidden', !shares.length);
  const key = JSON.stringify(shares);
  if (key === sharesKey) return;
  sharesKey = key;
  $('shares-info').replaceChildren(...shares.map((sh) => {
    const box = document.createElement('div');
    box.className = 'share-box';
    const h = Object.assign(document.createElement('b'), { textContent: sh.name + (sh.read_only ? ' (read-only)' : '') });
    box.append(h);
    const add = (label, code) => {
      box.append(Object.assign(document.createElement('div'), { className: 'muted small', textContent: label }));
      box.append(Object.assign(document.createElement('code'), { textContent: code }));
    };
    if (sh.mount_9p) add('Linux (fastest):', sh.mount_9p);
    if (sh.webdav_url) {
      add('Windows (command prompt):', `net use * "${sh.webdav_url}" /persistent:yes`);
      add('Linux / macOS (file manager → connect to server):', sh.webdav_url.replace('http://', 'dav://'));
    }
    if (!sh.mount_9p && !sh.webdav_url) add('', 'Not reachable: give the VM a NAT network card (or a NAT YorNet).');
    return box;
  }));
}

// ---------- Settings: network cards, USB, folders ----------
let bridges = { options: [], help: '' };
function nicOptions() {
  return [
    ['nat', 'NAT (internet via this computer)'],
    ['none', 'Not connected'],
    ...yornets.map((n) => [`yornet:${n.id}`, `${n.name} (${n.subnet}/${n.prefix})`]),
    ...bridges.options.map((b) => [`bridged:${b.value}`, `Bridged: ${b.label}${b.ready ? '' : ' (not ready yet, see explanation)'}`]),
  ];
}
function nicValue(m) {
  if (typeof m === 'string') return m;
  if (m.yornet) return `yornet:${m.yornet}`;
  if (m.bridged) return `bridged:${m.bridged}`;
  return 'nat';
}
function nicRow(mode = 'nat') {
  const tr = document.createElement('tr');
  const sel = document.createElement('select');
  sel.className = 'nic-mode';
  const opts = nicOptions();
  const v = nicValue(mode);
  if (!opts.some(([k]) => k === v)) opts.push([v, netLabel(mode)]);
  sel.innerHTML = opts.map(([k, l]) => `<option value="${esc(k)}">${esc(l)}</option>`).join('');
  sel.value = v;
  tr.innerHTML = '<td class="nic-no"></td><td></td><td class="mono nic-mac"></td><td><button type="button" class="mini danger">Clear</button></td>';
  tr.children[1].append(sel);
  tr.querySelector('button').onclick = () => { tr.remove(); renumberNics(); };
  return tr;
}
function renumberNics() {
  [...$('nic-rows').children].forEach((tr, i) => {
    tr.querySelector('.nic-no').textContent = i + 1;
    tr.querySelector('.nic-mac').textContent = i === 0 ? 'automatic, fixed per VM' : '';
  });
  $('nic-add').disabled = $('nic-rows').children.length >= 8;
}
$('nic-add').onclick = () => { $('nic-rows').append(nicRow('nat')); renumberNics(); };
const nicValues = () => [...$('nic-rows').querySelectorAll('.nic-mode')].map((s) => parseNet(s.value));

async function loadUsbSettings(v) {
  $('usb-rows').innerHTML = '<li class="muted">Looking for devices…</li>';
  const r = await invoke('host_usb').catch(() => ({ devices: [], help: '' }));
  $('usb-help').textContent = r.help;
  const chosen = new Map(v.usb_devices.map((d) => [`${d.vendor_id}:${d.product_id}`, d]));
  const all = [...r.devices];
  for (const d of v.usb_devices) {
    if (!all.some((x) => x.vendor_id === d.vendor_id && x.product_id === d.product_id)) all.push({ ...d, name: `${d.name || 'Device'} (not connected now)` });
  }
  $('usb-rows').replaceChildren(...(all.length ? all.map((d) => {
    const li = document.createElement('li');
    const cb = Object.assign(document.createElement('input'), {
      type: 'checkbox',
      checked: chosen.has(`${d.vendor_id}:${d.product_id}`),
      value: JSON.stringify({ vendor_id: d.vendor_id, product_id: d.product_id, name: d.name.replace(' (not connected now)', '') }),
    });
    li.append(cb, Object.assign(document.createElement('span'), { textContent: `${d.name} (${hex4(d.vendor_id)}:${hex4(d.product_id)})` }));
    return li;
  }) : [Object.assign(document.createElement('li'), { className: 'muted', textContent: 'No USB devices found.' })]));
}

async function loadPciSettings(v) {
  $('pci-rows').innerHTML = '<li class="muted">Looking for devices…</li>';
  const r = await invoke('host_pci').catch(() => ({ available: false, iommu: false, devices: [], help: '' }));
  const chosen = new Set((v.pci_devices ?? []).map((d) => d.address));
  $('pci-help').textContent = r.help;
  $('pci-bind').classList.add('hidden');
  if (!r.available) {
    // On another host still show what was chosen, so it does not silently disappear.
    $('pci-rows').replaceChildren(Object.assign(document.createElement('li'), { className: 'muted', textContent: 'Not possible here: PCI passthrough depends on your computer (the host), not on the system in the VM. On Windows and macOS QEMU cannot pass a device through. If your computer itself runs Linux, it works, also for a Windows or Linux VM.' }));
    for (const d of v.pci_devices ?? []) {
      const li = document.createElement('li');
      const cb = Object.assign(document.createElement('input'), { type: 'checkbox', checked: true, value: JSON.stringify(d) });
      li.append(cb, Object.assign(document.createElement('span'), { textContent: `${d.name || 'PCI device'} (${d.address})` }));
      $('pci-rows').append(li);
    }
    return;
  }
  if (!r.iommu) {
    $('pci-rows').replaceChildren(Object.assign(document.createElement('li'), { className: 'muted', textContent: 'The IOMMU is off. Turn on VT-d or AMD-Vi in the BIOS/UEFI and add intel_iommu=on or amd_iommu=on to the kernel command line.' }));
    return;
  }
  const items = r.devices.filter((d) => (d.class >> 8) !== 0x0604);
  $('pci-rows').replaceChildren(...items.map((d) => {
    const li = document.createElement('li');
    li.style.alignItems = 'flex-start';
    const cb = Object.assign(document.createElement('input'), {
      type: 'checkbox',
      checked: chosen.has(d.address),
      disabled: !d.ready && !chosen.has(d.address),
      value: JSON.stringify({ address: d.address, name: d.name }),
    });
    const text = document.createElement('div');
    const head = Object.assign(document.createElement('div'), { textContent: `${d.name} · ${d.address} (${hex4(d.vendor_id)}:${hex4(d.device_id)})` });
    const sub = Object.assign(document.createElement('div'), {
      className: 'muted small',
      textContent: d.ready ? 'Ready to pass through.' : `${d.problem ?? ''}${d.group_members.length ? ` Same group: ${d.group_members.join(', ')}.` : ''}`,
    });
    text.append(head, sub);
    if (!d.ready && d.iommu_group != null && (d.class >> 8) !== 0x0604) {
      const b = Object.assign(document.createElement('button'), { type: 'button', className: 'mini', textContent: 'Show command' });
      b.onclick = async () => {
        const all = [d.address, ...d.group_members];
        const parts = await Promise.all(all.map((a) => invoke('pci_bind_commands', { address: a }).catch(() => '')));
        $('pci-bind-text').textContent = parts.filter(Boolean).join('\n\n');
        $('pci-bind').classList.remove('hidden');
        $('pci-bind').open = true;
      };
      text.append(b);
    }
    li.append(cb, text);
    return li;
  }));
}

function shareRow(sh = { name: '', path: '', read_only: false }) {
  const tr = document.createElement('tr');
  tr.innerHTML = `
    <td><input class="sh-name" required pattern="[A-Za-z0-9_\\-]{1,31}" placeholder="documents"></td>
    <td><span class="row"><input class="sh-path" required><button type="button" class="mini sh-browse">…</button></span></td>
    <td><input class="sh-ro" type="checkbox"></td>
    <td><button type="button" class="mini danger sh-del">Clear</button></td>`;
  tr.querySelector('.sh-name').value = sh.name;
  tr.querySelector('.sh-path').value = sh.path;
  tr.querySelector('.sh-ro').checked = sh.read_only;
  tr.querySelector('.sh-del').onclick = () => tr.remove();
  tr.querySelector('.sh-browse').onclick = async () => {
    if (!T.dialog?.open) return;
    const p = await T.dialog.open({ directory: true });
    if (!p) return;
    tr.querySelector('.sh-path').value = p;
    const n = tr.querySelector('.sh-name');
    if (!n.value) n.value = String(p).split(/[\\/]/).filter(Boolean).pop().replace(/[^A-Za-z0-9_-]+/g, '-').slice(0, 31);
  };
  return tr;
}
$('share-add').onclick = () => $('share-rows').append(shareRow());

// ---------- Encryption ----------
$('t-crypt').onclick = async () => {
  const vm = current();
  if (!vm.encrypted) {
    if (!(await confirmBox(`Encrypt "${vm.name}"?\n\n• The whole disk is converted (can take a while).\n• Snapshots must be deleted first.\n• If you forget the password, the VM can no longer be opened.`))) return;
    const pw = await askPassword({ title: 'New password', text: 'Choose a strong password. YorVM does not store it anywhere.', confirm: true });
    if (!pw) return;
    await busy('Encrypting disk…', call('set_encryption', { id: vm.id, encrypt: true, password: pw }, 'VM is now encrypted'));
  } else {
    const pw = await askPassword({ title: 'Turn off encryption', text: 'Enter the current password. The disk is then stored unencrypted.' });
    if (!pw) return;
    await busy('Decrypting disk…', call('set_encryption', { id: vm.id, encrypt: false, password: pw }, 'Encryption turned off'));
  }
  refresh();
};

// ---------- YorNet editor ----------
let netSel = null;
const KIND = { nat: 'NAT', 'host-only': 'Host-only', segment: 'Segment' };
async function renderNets() {
  await loadNets();
  $('net-rows').replaceChildren(...yornets.map((n) => {
    const tr = document.createElement('tr');
    tr.className = n.id === netSel ? 'sel' : '';
    const st = n.status.running ? `active · ${Math.max(0, n.status.connections - (n.status.router ? 1 : 0))} VM('s)` : 'off';
    tr.innerHTML = '<td></td><td></td><td class="mono"></td><td class="small"></td>';
    [n.name, KIND[n.kind], `${n.subnet}/${n.prefix}`, st].forEach((t, i) => (tr.children[i].textContent = t));
    tr.onclick = () => { netSel = n.id; renderNets(); };
    return tr;
  }));
  const n = yornets.find((x) => x.id === netSel);
  $('net-form').classList.toggle('hidden', !n);
  if (n && $('net-form').dataset.id !== n.id) fillNet(n);
  if (n) fillNetDevices(n);
}
function fillNet(n) {
  $('net-form').dataset.id = n.id;
  $('ne-title').textContent = `${n.id}`;
  $('ne-name').value = n.name;
  $('ne-kind').value = n.kind;
  $('ne-subnet').value = n.subnet;
  $('ne-prefix').value = n.prefix;
  $('ne-bw').value = n.bandwidth_kbps;
  $('ne-loss').value = n.packet_loss_pct;
  $('nf-rows').replaceChildren(...n.forwards.map(nfRow));
  $('ne-error').textContent = '';
  $('ne-info').textContent = n.kind === 'segment'
    ? 'No router: give the VMs a fixed IP address in this subnet yourself.'
    : `Gateway/DNS ${n.gateway} · mask ${n.netmask} · DHCP from ${n.dhcp_start}. Your computer reaches VMs through port forwarding.`;
  $('ne-delete').disabled = n.used_by.length > 0;
  $('ne-delete').title = n.used_by.length ? `In use by ${n.used_by.join(', ')}` : '';
}
function fillNetDevices(n) {
  const macs = Object.entries(n.status.addresses);
  const byMac = {};
  for (const vm of vms) [vm.network, ...vm.extra_nics].forEach((m, i) => { byMac[vm.mac_addresses?.[i] ?? ''] = vm.name; });
  const items = [];
  if (n.used_by.length) items.push(`Set up at: ${n.used_by.join(', ')}`);
  for (const [mac, ip] of macs) items.push(`${ip}: ${mac}${byMac[mac] ? ` (${byMac[mac]})` : ''}`);
  if (!items.length) items.push(n.status.running ? 'No devices seen yet.' : 'The network starts as soon as a VM starts on it.');
  $('ne-devices').replaceChildren(...items.map((t) => Object.assign(document.createElement('li'), { textContent: t })));
}
function nfRow(f = { protocol: 'tcp', host_port: '', guest_ip: '', guest_port: '', expose_to_lan: false }) {
  const tr = pfRow(f);
  const td = document.createElement('td');
  td.innerHTML = '<input class="nf-ip" required placeholder="10.77.8.128">';
  td.firstChild.value = f.guest_ip;
  tr.insertBefore(td, tr.children[2]);
  return tr;
}
$('nf-add').onclick = () => $('nf-rows').append(nfRow());
$('btn-nets').onclick = () => { netSel = netSel ?? 'yornet8'; $('net-form').dataset.id = ''; $('nets-dialog').showModal(); renderNets(); };
$('net-add').onclick = async () => {
  const n = await call('create_yornet', { kind: $('net-new-kind').value, name: null }, 'Network added');
  netSel = n.id;
  $('net-form').dataset.id = '';
  renderNets();
};
$('net-reset').onclick = async () => {
  if (!(await confirmBox('Reset all YorNets to the defaults (YorNet1 host-only, YorNet8 NAT)? Your own networks will disappear.'))) return;
  try { await call('reset_yornets', {}, 'Defaults restored'); } catch { return; }
  netSel = 'yornet8';
  $('net-form').dataset.id = '';
  renderNets();
};
$('ne-delete').onclick = async () => {
  if (!(await confirmBox(`Delete network "${$('ne-name').value}"?`))) return;
  try { await call('delete_yornet', { id: netSel }, 'Network deleted'); } catch { return; }
  netSel = null;
  renderNets();
};
$('net-form').onsubmit = async (e) => {
  e.preventDefault();
  const net = {
    id: netSel,
    name: $('ne-name').value.trim(),
    kind: $('ne-kind').value,
    subnet: $('ne-subnet').value.trim(),
    prefix: +$('ne-prefix').value,
    bandwidth_kbps: +$('ne-bw').value || 0,
    packet_loss_pct: +$('ne-loss').value || 0,
    forwards: [...$('nf-rows').children].map((tr) => ({
      protocol: tr.querySelector('.pf-proto').value,
      host_port: +tr.querySelector('.pf-host').value,
      guest_ip: tr.querySelector('.nf-ip').value.trim(),
      guest_port: +tr.querySelector('.pf-guest').value,
      expose_to_lan: tr.querySelector('.pf-lan').checked,
    })),
  };
  try {
    await invoke('update_yornet', { net });
    toast('Network saved');
    $('net-form').dataset.id = '';
    renderNets();
  } catch (err) {
    $('ne-error').textContent = String(err);
  }
};
setInterval(() => { if ($('nets-dialog').open) { loadNets().then(() => { const n = yornets.find((x) => x.id === netSel); if (n) fillNetDevices(n); }); } }, 3000);

// ---------- System check: what the computer still needs ----------
let checks = [];
function renderChecks() {
  const missing = checks.filter((c) => !c.ok);
  const banner = $('setup-banner');
  if (!missing.length || banner.dataset.later) { banner.classList.add('hidden'); return; }
  const fixable = missing.filter((c) => c.auto);
  const reboot = missing.filter((c) => !c.auto && c.needs_reboot);
  $('setup-text').textContent = fixable.length
    ? `Still to set up: ${fixable.map((c) => c.title).join(', ')}. YorVM can do this automatically.`
    : reboot.length
      ? `${reboot.map((c) => c.title).join(', ')}: restart your computer to activate this.`
      : missing.map((c) => `${c.title}: ${c.detail}`).join(' ');
  $('setup-go').classList.toggle('hidden', !fixable.length);
  banner.title = missing.map((c) => `${c.title}: ${c.detail}`).join('\n');
  banner.classList.remove('hidden');
}
async function loadChecks() {
  checks = (await invoke('host_checks').catch(() => [])) ?? [];
  renderChecks();
}
$('setup-later').onclick = () => { $('setup-banner').dataset.later = '1'; renderChecks(); };
$('setup-go').onclick = async () => {
  try {
    checks = await busy('Setting up… (confirm the window of your system)', call('host_fix'));
    const reboot = checks.some((c) => !c.ok && c.needs_reboot);
    toast(reboot ? 'Set up. Restart your computer to activate everything.' : 'Everything is set up', reboot);
  } catch { /* already shown */ }
  renderChecks();
};

// ---------- Updates of YorVM ----------
async function checkUpdate() {
  try {
    const u = await invoke('check_update');
    if (!u) return;
    $('update-text').textContent = `YorVM ${u.version} is available.`;
    $('update-banner').classList.remove('hidden');
  } catch { /* offline or no update server: ignore silently */ }
}
$('update-later').onclick = () => $('update-banner').classList.add('hidden');
$('update-go').onclick = async () => {
  if (!(await confirmBox('Update YorVM? The update is checked for its signature, installed, and YorVM restarts.'))) return;
  try { await busy('Downloading and installing update…', call('install_update')); } catch { /* already shown */ }
};

init().catch((e) => toast('Startup failed: ' + e, true));

// ---------- Self-test ----------
let selftestText = '';
async function runSelftest() {
  const list = $('selftest-list');
  list.innerHTML = '<li class="muted">Testing…</li>';
  $('selftest-saved').textContent = '';
  $('selftest-run').disabled = true;
  try {
    const r = await invoke('run_selftest');
    selftestText = r.text;
    list.innerHTML = '';
    for (const i of r.report.items) {
      const li = document.createElement('li');
      li.className = 'st-' + i.status;
      const head = document.createElement('strong');
      head.textContent = i.title;
      const det = document.createElement('span');
      det.className = 'muted small';
      det.textContent = i.detail;
      li.append(head, det);
      list.append(li);
    }
    $('selftest-saved').textContent = r.saved ? `Report saved: ${r.saved}` : '';
  } catch (e) {
    list.innerHTML = '';
    toast(String(e), true);
  } finally {
    $('selftest-run').disabled = false;
  }
}
$('btn-selftest').onclick = () => { $('selftest-dialog').showModal(); runSelftest(); };
$('selftest-run').onclick = runSelftest;
$('selftest-copy').onclick = async () => {
  try { await navigator.clipboard.writeText(selftestText); toast('Copied'); } catch { toast('Copying failed', true); }
};
