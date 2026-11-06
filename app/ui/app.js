// YorVM UI – plain JavaScript (ES-module), geen bundler nodig.
import RFB from './vendor/novnc/core/rfb.js';

const T = window.__TAURI__;
const invoke = T.core.invoke;
const $ = (id) => document.getElementById(id);

let host = null;
let templates = [];
let vms = [];
let selected = null;

function toast(msg, isError = false) {
  const t = $('toast');
  t.textContent = msg;
  t.className = 'toast' + (isError ? ' err' : '');
  clearTimeout(t._h);
  t._h = setTimeout(() => t.classList.add('hidden'), isError ? 7000 : 3000);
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

async function confirmBox(msg) {
  if (T.dialog?.ask) return T.dialog.ask(msg, { title: 'YorVM', kind: 'warning' });
  return window.confirm(msg);
}

const ARCH_LABEL = { x86_64: 'x86_64', aarch64: 'ARM64', riscv64: 'RISC-V' };
const OS_LABEL = { linux: 'Linux', windows: 'Windows', macos: 'macOS', freebsd: 'FreeBSD', netbsd: 'NetBSD', other: 'onbekend' };

// ---------- Laden ----------
async function init() {
  host = await call('host_info');
  templates = await call('list_templates');
  document.title = host.app_name;
  $('app-name').textContent = host.app_name;
  const accel = host.info.native_accel ? host.info.native_accel.toUpperCase() : 'geen (alleen emulatie)';
  $('host-line').innerHTML =
    `${OS_LABEL[host.info.os]} · ${ARCH_LABEL[host.info.arch] ?? '?'}<br>Accelerator: ${accel}`;
  $('qemu-warning').classList.toggle('hidden', host.qemu_found);

  $('n-template').innerHTML = templates.map((t) => `<option value="${t.key}">${t.label}</option>`).join('');
  await refresh();
  setInterval(refresh, 3000); // status bijwerken als een VM-venster gesloten wordt
}

async function refresh() {
  vms = await invoke('list_vms').catch(() => vms);
  renderList();
  if (selected && !vms.find((v) => v.id === selected)) selected = null;
  renderDetail();
}

// ---------- Lijst ----------
function renderList() {
  const nav = $('vm-list');
  nav.replaceChildren(...vms.map((vm) => {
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
  const vm = vms.find((v) => v.id === selected);
  $('empty').classList.toggle('hidden', !!vm);
  $('empty-hint').textContent = vms.length ? 'Kies links een VM.' : 'Maak links je eerste VM aan.';
  $('detail').classList.toggle('hidden', !vm);
  if (!vm) return;

  $('d-name').textContent = vm.name;
  const rt = vm.runtime;
  const speedBadge = rt
    ? (rt.accelerator && rt.accelerator !== 'tcg'
        ? `<span class="badge ok">${rt.accelerator.toUpperCase()} actief</span>`
        : `<span class="badge ${rt.accel_fallback ? 'warn' : 'slow'}">emulatie (TCG)</span>`)
    : (vm.native ? '<span class="badge ok">native snelheid</span>' : '<span class="badge slow">emulatie (trager)</span>');
  const TPM_LABEL = { emulated: 'TPM 2.0', bypass: 'TPM-controle overgeslagen', missing: 'geen TPM (swtpm ontbreekt)' };
  $('d-badges').innerHTML = [
    `<span class="badge">${ARCH_LABEL[vm.arch]}</span>`,
    speedBadge,
    rt?.secure_boot ? '<span class="badge ok">Secure Boot</span>' : '',
    rt && TPM_LABEL[rt.tpm] ? `<span class="badge ${rt.tpm === 'emulated' ? 'ok' : 'slow'}">${TPM_LABEL[rt.tpm]}</span>` : '',
    vm.paused ? '<span class="badge slow">gepauzeerd</span>'
      : vm.running ? '<span class="badge ok">draait</span>' : '<span class="badge">uit</span>',
  ].join('');

  const r = vm.running;
  $('d-start').classList.toggle('hidden', r);
  $('d-start-iso').classList.toggle('hidden', r || !vm.iso);
  for (const id of ['d-stop', 'd-kill']) $(id).classList.toggle('hidden', !r);
  $('d-pause').classList.toggle('hidden', !r || vm.paused);
  $('d-resume').classList.toggle('hidden', !r || !vm.paused);
  $('d-delete').disabled = r;
  $('d-window').parentElement.classList.toggle('hidden', r);

  const warn = $('accel-warning');
  warn.classList.toggle('hidden', !rt?.accel_fallback);
  if (rt?.accel_fallback) warn.textContent = 'Hardwareversnelling werkt niet; de VM draait via emulatie en is daardoor traag. ' + host.accel_help;

  updateScreen(vm);

  const rows = [
    ['CPU\'s', vm.cpus],
    ['Geheugen', `${vm.memory_mb} MB`],
    ['Schijf', `${vm.disk_gb} GB (${vm.disk_bus})`],
    ['Netwerk', vm.nic],
    ['ISO', vm.iso ?? '–'],
    ['Template', vm.template ?? '–'],
  ];
  $('d-config').innerHTML = rows.map(([k]) => `<dt>${k}</dt><dd></dd>`).join('');
  $('d-config').querySelectorAll('dd').forEach((dd, i) => (dd.textContent = rows[i][1]));

  if (forceSnaps || lastDetailId !== vm.id) loadSnapshots();
  lastDetailId = vm.id;
}

async function loadSnapshots() {
  const id = selected;
  const list = $('snap-list');
  let snaps = [];
  try { snaps = await invoke('list_snapshots', { id }); } catch { /* schijf bezet of QEMU ontbreekt */ }
  if (id !== selected) return;
  if (!snaps.length) { list.innerHTML = '<li class="muted">Nog geen snapshots</li>'; return; }
  list.replaceChildren(...snaps.map((name) => {
    const li = document.createElement('li');
    const span = document.createElement('span');
    span.textContent = name;
    const btns = document.createElement('span');
    btns.className = 'row';
    const apply = Object.assign(document.createElement('button'), { className: 'mini', textContent: 'Terugzetten' });
    apply.onclick = async () => {
      if (!(await confirmBox(`VM terugzetten naar "${name}"? Niet-opgeslagen wijzigingen gaan verloren.`))) return;
      await call('snapshot', { id, action: 'apply', name }, 'Snapshot teruggezet');
    };
    const del = Object.assign(document.createElement('button'), { className: 'mini danger', textContent: 'Verwijder' });
    del.onclick = async () => {
      await call('snapshot', { id, action: 'delete', name }, 'Snapshot verwijderd');
      loadSnapshots();
    };
    btns.append(apply, del);
    li.append(span, btns);
    return li;
  }));
}

// ---------- Acties ----------
const act = (fn) => async () => { try { await fn(); } finally { refresh(); } };
async function startVm(bootIso) {
  const btns = [$('d-start'), $('d-start-iso')];
  btns.forEach((b) => (b.disabled = true));
  toast('VM wordt gestart…');
  try {
    const info = await call('start_vm', { id: selected, bootIso, window: $('d-window').checked });
    toast(info.accel_fallback ? 'Gestart, maar zonder hardwareversnelling' : 'VM gestart', info.accel_fallback);
  } finally {
    btns.forEach((b) => (b.disabled = false));
  }
}
$('d-start').onclick = act(() => startVm(false));
$('d-start-iso').onclick = act(() => startVm(true));
$('s-cad').onclick = () => call('send_ctrl_alt_del', { id: selected });
$('s-full').onclick = () => $('screen').requestFullscreen?.();
$('d-pause').onclick = act(() => call('pause_vm', { id: selected, pause: true }, 'Gepauzeerd'));
$('d-resume').onclick = act(() => call('pause_vm', { id: selected, pause: false }, 'Hervat'));
$('d-stop').onclick = act(() => call('stop_vm', { id: selected, force: false }, 'Afsluitsignaal verstuurd'));
$('d-kill').onclick = act(async () => {
  if (await confirmBox('VM hard uitschakelen? Dit is als de stekker eruit trekken.')) {
    await call('stop_vm', { id: selected, force: true }, 'VM gestopt');
  }
});
$('d-delete').onclick = act(async () => {
  const vm = vms.find((v) => v.id === selected);
  if (await confirmBox(`"${vm.name}" en de virtuele schijf definitief verwijderen?`)) {
    await call('delete_vm', { id: selected }, 'VM verwijderd');
    selected = null;
  }
});
$('snap-form').onsubmit = async (e) => {
  e.preventDefault();
  const name = $('snap-name').value.trim();
  await call('snapshot', { id: selected, action: 'create', name }, 'Snapshot gemaakt');
  $('snap-name').value = '';
  loadSnapshots();
};

// ---------- Nieuwe VM ----------
function applyTemplate() {
  const t = templates.find((x) => x.key === $('n-template').value);
  $('n-cpus').value = t.cpus;
  $('n-mem').value = t.memory_mb;
  $('n-disk').value = t.disk_gb;
  $('n-note').textContent = t.note;
  const native = host.info.arch === t.arch && host.info.native_accel;
  $('n-speed').textContent = native
    ? '✓ Draait op native snelheid op deze computer.'
    : '⚠ Deze architectuur wordt geëmuleerd op deze computer en is merkbaar trager.';
}
$('n-template').onchange = applyTemplate;
$('btn-new').onclick = () => {
  $('new-form').reset();
  $('n-error').textContent = '';
  applyTemplate();
  $('new-dialog').showModal();
};
$('n-cancel').onclick = () => $('new-dialog').close();
$('n-browse').onclick = async () => {
  if (!T.dialog?.open) { $('n-iso').focus(); return; }
  const p = await T.dialog.open({ filters: [{ name: 'Schijfimage', extensions: ['iso', 'img'] }] });
  if (p) $('n-iso').value = p;
};
$('new-form').onsubmit = async (e) => {
  e.preventDefault();
  $('n-create').disabled = true;
  try {
    const vm = await invoke('create_vm', {
      req: {
        template: $('n-template').value,
        name: $('n-name').value.trim(),
        iso: $('n-iso').value.trim() || null,
        cpus: +$('n-cpus').value,
        memory_mb: +$('n-mem').value,
        disk_gb: +$('n-disk').value,
      },
    });
    $('new-dialog').close();
    selected = vm.id;
    toast(`"${vm.name}" aangemaakt`);
    await refresh();
  } catch (err) {
    $('n-error').textContent = String(err);
  } finally {
    $('n-create').disabled = false;
  }
};

// ---------- Scherm in de app (noVNC) ----------
let rfb = null;
let rfbKey = null; // "<vm-id>:<ws-poort>"

function updateScreen(vm) {
  const vnc = vm.running ? vm.runtime?.vnc : null;
  $('screen-card').classList.toggle('hidden', !vnc);
  const key = vnc ? `${vm.id}:${vnc.ws_port}` : null;
  if (key === rfbKey) return;
  if (rfb) { try { rfb.disconnect(); } catch { /* al dicht */ } }
  rfb = null;
  rfbKey = key;
  $('screen').replaceChildren();
  if (!vnc) return;

  $('screen-status').textContent = 'Verbinden…';
  rfb = new RFB($('screen'), `ws://127.0.0.1:${vnc.ws_port}`, { credentials: { password: vnc.password } });
  rfb.scaleViewport = true;
  rfb.resizeSession = false;
  rfb.focusOnClick = true;
  rfb.addEventListener('connect', () => { $('screen-status').textContent = 'Verbonden'; });
  rfb.addEventListener('disconnect', () => {
    $('screen-status').textContent = 'Verbinding verbroken';
    if (rfbKey === key) { rfb = null; rfbKey = null; }
  });
  rfb.addEventListener('credentialsrequired', () => rfb.sendCredentials({ password: vnc.password }));
}

init().catch((e) => toast('Opstarten mislukt: ' + e, true));
