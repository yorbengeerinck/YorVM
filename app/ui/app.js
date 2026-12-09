// YorVM UI: plain JavaScript (ES-module), geen bundler nodig.
import RFB from './vendor/novnc/core/rfb.js';
import { releaseCapture } from './vendor/novnc/core/util/events.js';

// noVNC vangt de muis tussen indrukken en loslaten met een onzichtbare laag over
// het hele venster. Laat je de knop los in een ander venster (b.v. een
// seamless-venster), dan blijft die laag staan en komt geen klik meer aan in de
// VM. Bij elk verlaten van het venster de vangst daarom loslaten.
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

// ---------- Hulpfuncties ----------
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

/** Toon een "bezig"-venster tijdens lang werk (schijven omzetten e.d.). */
// Voortgangsmeldingen staan in de top layer (popover): altijd bovenop dialogen en
// zonder de rest van de app te blokkeren, zodat je door kunt werken terwijl iets bezig is.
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
  if (open) d.hidePopover(); // opnieuw tonen: komt weer bovenaan de top layer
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

// Sluiten terwijl een VM draait: YorVM sluit pas als alle VM's gestopt zijn.
// Eerst netjes (aan-uitknop, het OS in de VM sluit zelf af), met de keuze om
// hard te stoppen als een VM niet reageert.
let quitBusy = false;
T.event?.listen?.('close-requested', async () => {
  if (quitBusy) { $('quit-dialog').showModal(); return; }
  const n = await invoke('running_count').catch(() => 1);
  if (!n) { invoke('quit_app'); return; }
  const ok = await confirmBox(`Er ${n === 1 ? 'draait nog 1 VM' : `draaien nog ${n} VM's`}. YorVM sluit ${n === 1 ? 'die' : 'ze'} nu netjes af (zoals de aan-uitknop) en sluit daarna zelf.\n\nDoorgaan?`);
  if (!ok) return;
  quitBusy = true;
  const dlg = $('quit-dialog');
  const started = Date.now();
  $('quit-status').textContent = 'VM\'s worden afgesloten…';
  $('quit-hint').hidden = true;
  dlg.showModal();
  let left = await invoke('stop_all', { force: false }).catch(() => n);
  let lastPoke = Date.now();
  while (quitBusy && left > 0) {
    await new Promise((r) => setTimeout(r, 1000));
    left = await invoke('running_count').catch(() => left);
    const secs = Math.round((Date.now() - started) / 1000);
    $('quit-status').textContent = `Nog ${left === 1 ? '1 VM draait' : `${left} VM's draaien`} (${secs} s). YorVM sluit zodra alles gestopt is.`;
    // Sommige systemen negeren de eerste druk (b.v. een vergrendeld scherm).
    if (Date.now() - lastPoke > 20000) { lastPoke = Date.now(); invoke('stop_all', { force: false }).catch(() => {}); }
    if (secs >= 30) $('quit-hint').hidden = false;
  }
  if (quitBusy) { dlg.close(); invoke('quit_app'); }
});
$('quit-force')?.addEventListener('click', async () => {
  const ok = await confirmBox('Hard stoppen is zoals de stekker eruit trekken: niet opgeslagen werk in de VM gaat verloren. Doorgaan?');
  if (ok) await invoke('stop_all', { force: true }).catch(() => {});
});
$('quit-dialog')?.addEventListener('cancel', (e) => { e.preventDefault(); $('quit-cancel').click(); });
$('quit-cancel')?.addEventListener('click', () => {
  quitBusy = false;
  invoke('cancel_quit').catch(() => {});
  $('quit-dialog').close();
  toast('Sluiten geannuleerd. VM\'s die al aan het afsluiten waren, gaan wel verder.');
});

async function confirmBox(msg) {
  if (T.dialog?.ask) return T.dialog.ask(msg, { title: 'YorVM', kind: 'warning', okLabel: 'Ja', cancelLabel: 'Nee' });
  return window.confirm(msg);
}

/**
 * Vraag een wachtwoord. `confirm` = twee keer laten typen (nieuw wachtwoord).
 * Geeft de tekst terug, of null bij Annuleren.
 */
function askPassword({ title = 'Wachtwoord', text = '', confirm = false } = {}) {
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
      if (!v) { $('pw-error').textContent = 'Vul een wachtwoord in'; return; }
      if (confirm && v !== $('pw-again').value) { $('pw-error').textContent = 'De wachtwoorden verschillen'; return; }
      d.close();
      finish(v);
    };
    d.onclose = () => finish(null);
    d.showModal();
    $('pw-input').focus();
  });
}

/** Wachtwoord als de VM versleuteld is; `undefined` als de gebruiker annuleert. */
async function vmPassword(vm, why) {
  if (!vm?.encrypted) return null;
  const pw = await askPassword({ title: vm.name, text: why || 'Deze VM is versleuteld.' });
  return pw === null ? undefined : pw;
}

const netName = (id) => yornets.find((n) => n.id === id)?.name ?? id;
function netLabel(m) {
  if (m === 'nat') return 'NAT';
  if (m === 'none') return 'geen';
  if (m?.yornet) return netName(m.yornet);
  if (m?.bridged) return `bridged (${m.bridged})`;
  return String(m);
}
const hex4 = (n) => n.toString(16).padStart(4, '0');

document.querySelectorAll('dialog .cancel').forEach((b) => (b.onclick = () => b.closest('dialog').close()));

const ARCH_LABEL = { x86_64: 'x86_64', aarch64: 'ARM64', riscv64: 'RISC-V' };
const OS_LABEL = { linux: 'Linux', windows: 'Windows', macos: 'macOS', freebsd: 'FreeBSD', netbsd: 'NetBSD', other: 'onbekend' };
const current = () => vms.find((v) => v.id === selected);

// ---------- Laden ----------
async function init() {
  host = await call('host_info');
  templates = await call('list_templates');
  document.title = host.app_name;
  $('app-name').textContent = host.app_name;
  const accel = host.info.native_accel ? host.info.native_accel.toUpperCase() : 'geen (alleen emulatie)';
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
const GT = { ready: 'klaar (virtio-win-cd hangt aan de VM)', absent: 'worden opgehaald zodra nodig', failed: 'download mislukt; wordt opnieuw geprobeerd' };
async function refresh() {
  vms = await invoke('list_vms').catch(() => vms);
  if (vms.some((v) => v.windows_guest)) {
    const st = await invoke('guest_tools_status').catch(() => null);
    if (st) guestTools = st.state === 'downloading' ? `downloaden… ${st.percent}%` : GT[st.state];
  }
  if (selected && !current()) selected = null;
  renderList();
  renderDetail();
}

// ---------- Lijst ----------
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
  $('empty-hint').textContent = vms.length ? 'Kies links een VM.' : 'Maak links je eerste VM aan, of importeer er een uit VirtualBox of VMware.';
  if (!vm) { updateScreen(null); return; }

  $('d-name').textContent = vm.name;
  const rt = vm.runtime;
  const speedBadge = rt
    ? (rt.accelerator && rt.accelerator !== 'tcg'
        ? `<span class="badge ok">${esc(rt.accelerator.toUpperCase())} actief</span>`
        : `<span class="badge ${rt.accel_fallback ? 'warn' : 'slow'}">emulatie (TCG)</span>`)
    : (vm.native ? '<span class="badge ok">native snelheid</span>' : '<span class="badge slow">emulatie (trager)</span>');
  const TPM_LABEL = { emulated: 'TPM 2.0', bypass: 'TPM-controle overgeslagen', missing: 'geen TPM (swtpm ontbreekt)' };
  $('d-badges').innerHTML = [
    `<span class="badge">${ARCH_LABEL[vm.arch]}</span>`,
    speedBadge,
    rt?.secure_boot ? '<span class="badge ok">Secure Boot</span>' : '',
    rt && TPM_LABEL[rt.tpm] ? `<span class="badge ${rt.tpm === 'emulated' ? 'ok' : 'slow'}">${TPM_LABEL[rt.tpm]}</span>` : '',
    vm.cloned_from ? `<span class="badge">kloon van ${esc(vm.cloned_from)}</span>` : '',
    vm.encrypted ? '<span class="badge ok">versleuteld</span>' : '',
    rt?.unattended ? '<span class="badge ok">automatische installatie</span>' : '',
    vm.paused ? `<span class="badge slow">${{ suspended: 'slaapstand', 'io-error': 'schijffout' }[vm.state] || 'gepauzeerd'}</span>`
      : vm.running ? '<span class="badge ok">draait</span>' : '<span class="badge">uit</span>',
  ].join('');

  const r = vm.running;
  $('d-start').classList.toggle('hidden', r);
  for (const id of ['d-stop', 'd-kill', 'd-reset']) $(id).classList.toggle('hidden', !r);
  // Tijdens een automatische installatie draait er nog geen SSH-server.
  $('d-ssh').classList.toggle('hidden', !r || !!vm.windows_guest || !!vm.runtime?.unattended);
  $('d-pause').classList.toggle('hidden', !r || vm.paused);
  $('d-resume').classList.toggle('hidden', !r || !vm.paused);
  $('d-delete').disabled = r;
  $('d-window').parentElement.classList.toggle('hidden', r);
  for (const id of ['t-settings', 't-clone', 't-export', 't-check', 't-crypt']) $(id).disabled = r;
  $('tools-hint').classList.toggle('hidden', !r);

  const warn = $('accel-warning');
  warn.classList.toggle('hidden', !rt?.accel_fallback);
  if (rt?.accel_fallback) warn.textContent = 'Hardwareversnelling werkt niet; de VM draait via emulatie en is daardoor traag. ' + (rt.accel_fallback_reason ? 'Reden: ' + rt.accel_fallback_reason : host.accel_help);

  const fw = vm.secure_boot ? 'UEFI + Secure Boot' : (vm.uefi || vm.arch !== 'x86_64') ? 'UEFI' : 'BIOS';
  const pf = vm.port_forwards.map((p) => `${p.protocol} ${p.host_port}→${p.guest_port}`).join(', ');
  const rows = [
    ['CPU\'s', vm.cpus],
    ['Geheugen', `${vm.memory_mb} MB`],
    ['Schijf', `${vm.disk_gb} GB (${vm.disk_bus})`],
    ['Firmware', fw + (vm.tpm ? ' + TPM' : '')],
    ['Netwerk', [vm.network, ...vm.extra_nics].map(netLabel).join(' + ') + ` (${vm.nic})`],
    ['Poorten', pf || '-'],
    ['USB', vm.usb_devices.map((d) => d.name || `${hex4(d.vendor_id)}:${hex4(d.product_id)}`).join(', ') || '-'],
    ['Gedeelde mappen', vm.shares.map((x) => x.name + (x.read_only ? ' (alleen-lezen)' : '')).join(', ') || '-'],
    ['Geluid', vm.sound ? (rt ? (rt.audio ? `aan (${rt.audio})` : 'aan, maar geen geluidssysteem gevonden') : 'aan') : 'uit'],
    ['Klembord', vm.clipboard ? 'gedeeld' : 'uit'],
    ['Schermen', vm.windows_guest || !(vm.screens > 1) ? '1' : String(vm.screens)],
    ...(vm.extra_args?.length ? [['QEMU-argumenten', vm.extra_args.join(' ')]] : []),
    ['Versleuteling', vm.encrypted ? 'AES-256 (LUKS)' : 'uit'],
    ...(vm.windows_guest ? [['Drivers in de VM', guestTools]] : []),
    ['ISO', vm.iso ?? '-'],
    ['Notities', vm.notes || '-'],
    ['QEMU-log', `${host.data_dir}/${vm.id}/qemu.log`],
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
  try { nodes = await invoke('snapshot_tree', { id }); } catch { /* schijf bezet of QEMU ontbreekt */ }
  if (id !== selected) return;
  if (!nodes.length) { list.innerHTML = '<li class="muted">Nog geen snapshots</li>'; return; }
  const kids = (p) => nodes.filter((n) => (n.parent ?? null) === p);
  const build = (parent) => kids(parent).map((n) => {
    const li = document.createElement('li');
    const row = document.createElement('div');
    row.className = 'snap-node' + (n.current ? ' current' : '');
    const label = document.createElement('span');
    const name = Object.assign(document.createElement('span'), { className: 'name' + (n.auto ? ' muted' : ''), textContent: n.name });
    const when = Object.assign(document.createElement('div'), {
      className: 'when',
      textContent: new Date(n.date * 1000).toLocaleString() + (n.with_memory ? ' · met geheugen' : ''),
    });
    label.append(name, when);
    const btns = document.createElement('span');
    btns.className = 'row';
    const apply = Object.assign(document.createElement('button'), { className: 'mini', textContent: 'Terugzetten' });
    apply.onclick = () => snapAction(id, 'apply', n.name);
    const del = Object.assign(document.createElement('button'), { className: 'mini danger', textContent: 'Verwijder' });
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
  if (action === 'apply' && !(await confirmBox(`VM terugzetten naar "${name}"?\nDe huidige toestand wordt eerst automatisch bewaard als vangnet.`))) return;
  if (action === 'delete' && !(await confirmBox(`Snapshot "${name}" verwijderen?`))) return;
  const password = vm?.running ? null : await vmPassword(vm);
  if (password === undefined) return;
  const msg = { create: 'Snapshot gemaakt', apply: 'Teruggezet (vangnet-snapshot gemaakt)', delete: 'Snapshot verwijderd' }[action];
  const busyText = { create: 'Snapshot maken…', apply: 'Snapshot terugzetten…', delete: 'Snapshot verwijderen…' }[action];
  try {
    const note = await busy(busyText, call('snapshot', { id, action, name, password }, msg));
    if (note) toast(note);
  } catch { /* al getoond */ }
  loadSnapshots();
}

// ---------- VM-acties ----------
const act = (fn) => async () => { try { await fn(); } catch { /* al getoond */ } finally { refresh(); } };

async function startVm(bootIso) {
  const btns = [$('d-start')];
  btns.forEach((b) => (b.disabled = true));
  toast('VM wordt gestart…');
  try {
    const password = await vmPassword(current(), 'Deze VM is versleuteld. Geef het wachtwoord om te starten.');
    if (password === undefined) return;
    const info = await call('start_vm', { id: selected, bootIso, window: $('d-window').checked, password });
    toast(info.accel_fallback ? 'Gestart, maar zonder hardwareversnelling' : 'VM gestart', info.accel_fallback);
  } finally {
    btns.forEach((b) => (b.disabled = false));
  }
}
// Gewoon klikken: YorVM kiest zelf (lege schijf + ISO = installeren).
// Shift+klik: eenmalig van de ISO, voor specialisten (herstel-ISO e.d.).
$('d-start').onclick = (e) => act(() => startVm(e.shiftKey && !!current()?.iso))();
$('d-pause').onclick = act(() => call('pause_vm', { id: selected, pause: true }, 'Gepauzeerd'));
$('d-resume').onclick = act(() => call('pause_vm', { id: selected, pause: false }, 'Hervat'));
// Terminal (SSH): gebruikersnaam per VM onthouden (alleen op deze computer).
const sshKey = (id) => `yorvm-ssh-user:${id}`;
async function openSsh(user) {
  $('ssh-error').textContent = '';
  try {
    const port = await busy('Terminal openen…', invoke('open_ssh', { id: selected, user }));
    try { localStorage.setItem(sshKey(selected), user); } catch { /* alleen niet onthouden */ }
    toast(`Terminal geopend: ssh naar poort ${port}. De eerste keer vraagt ssh of je de VM vertrouwt (yes) en je wachtwoord.`);
    return true;
  } catch (e) { $('ssh-error').textContent = String(e); return false; }
}
$('d-ssh').onclick = async () => {
  let saved = null;
  try { saved = localStorage.getItem(sshKey(selected)); } catch { /* geen opslag */ }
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
  if (await confirmBox('VM herstarten? Niet-opgeslagen werk in de VM gaat verloren.')) {
    await call('reset_vm', { id: selected }, 'VM wordt herstart');
  }
});
$('d-stop').onclick = act(() => call('stop_vm', { id: selected, force: false }, 'Afsluitsignaal verstuurd'));
$('d-kill').onclick = act(async () => {
  if (await confirmBox('VM hard uitschakelen? Dit is als de stekker eruit trekken.')) {
    await call('stop_vm', { id: selected, force: true }, 'VM gestopt');
  }
});
$('d-delete').onclick = act(async () => {
  const vm = current();
  if (await confirmBox(`"${vm.name}" en de virtuele schijf definitief verwijderen?`)) {
    await call('delete_vm', { id: selected }, 'VM verwijderd');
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

// ---------- Nieuwe VM ----------
function applyTemplate() {
  const t = templates.find((x) => x.key === $('n-template').value);
  $('n-cpus').value = t.cpus;
  $('n-mem').value = t.memory_mb;
  $('n-disk').value = t.disk_gb;
  $('n-note').textContent = t.note;
  const native = host.info.arch === t.arch && host.info.native_accel;
  $('n-speed').textContent = native
    ? 'Draait op native snelheid op deze computer.'
    : 'Deze architectuur wordt geëmuleerd op deze computer en is merkbaar trager.';
}
$('n-template').onchange = () => { applyTemplate(); detectInstaller(); };
$('btn-new').onclick = async () => {
  $('new-form').reset();
  $('n-error').textContent = '';
  const fillNet = () => {
    const keep = $('n-net').value;
    $('n-net').innerHTML = '<option value="nat">NAT (internet via deze computer)</option>'
      + yornets.map((n) => `<option value="yornet:${esc(n.id)}">${esc(n.name)} (${esc(n.subnet)}/${n.prefix})</option>`).join('')
      + '<option value="none">Geen netwerk</option>';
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
  if (!iso) { $('n-auto-detect').textContent = 'Kies eerst een ISO. Ondersteund: Windows 10/11, Ubuntu 22.04+ en Debian.'; return; }
  const kind = await invoke('detect_installer', { path: iso }).catch(() => null);
  $('n-auto-detect').textContent = kind
    ? `${INSTALLER_LABEL[kind]}-installatie herkend: kan volledig automatisch.`
    : 'Deze ISO wordt niet herkend voor automatische installatie (dan installeer je zoals gewoonlijk).';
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
  const p = await T.dialog.open({ filters: [{ name: 'Schijfimage', extensions: ['iso', 'img'] }] });
  if (p) input.value = p;
}
$('n-browse').onclick = async () => { await browseIso($('n-iso')); detectInstaller(); };
$('new-form').onsubmit = async (e) => {
  e.preventDefault();
  if ($('n-crypt').checked && $('n-cpass').value !== $('n-cpass2').value) {
    $('n-error').textContent = 'De versleutelingswachtwoorden verschillen';
    return;
  }
  if ($('n-crypt').checked && !$('n-cpass').value) {
    $('n-error').textContent = 'Kies een wachtwoord voor de versleuteling';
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
    const vm = await busy('VM aanmaken…', invoke('create_vm', {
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
    toast(auto ? `"${vm.name}" aangemaakt. Klik "Starten": de installatie loopt vanzelf.` : `"${vm.name}" aangemaakt`);
    await refresh();
  } catch (err) {
    $('n-error').textContent = String(err);
  } finally {
    $('n-create').disabled = false;
  }
};

// ---------- Instellingen ----------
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
    <td><button type="button" class="mini danger">Wis</button></td>`;
  tr.querySelector('.pf-proto').value = pf.protocol;
  tr.querySelector('.pf-host').value = pf.host_port;
  tr.querySelector('.pf-guest').value = pf.guest_port;
  tr.querySelector('.pf-lan').checked = pf.expose_to_lan;
  tr.querySelector('button').onclick = () => tr.remove();
  return tr;
}
$('pf-add').onclick = () => $('pf-rows').append(pfRow());

$('t-settings').onclick = async () => {
  // Meteen openen met wat we al weten; verse gegevens komen erachteraan.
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
  // Netwerken en netwerkkaarten van de host op de achtergrond ophalen.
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
  // Laatste versie van de config (b.v. na een wijziging elders) erachteraan.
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
    const password = grows ? await vmPassword(editing, 'De schijf wordt vergroot; daarvoor is het wachtwoord nodig.') : null;
    if (password === undefined) return;
    await busy(grows ? 'Schijf vergroten…' : 'Opslaan…', invoke('update_vm', { config, password }));
    await loadNets();
    $('set-dialog').close();
    toast(grows ? 'Opgeslagen. Vergroot nu ook de partitie in de VM.' : 'Instellingen opgeslagen');
    refresh();
  } catch (err) {
    $('s-error').textContent = String(err);
  } finally {
    $('s-save').disabled = false;
  }
};

// ---------- Klonen ----------
$('t-clone').onclick = () => {
  $('c-name').value = `${current().name} (kloon)`;
  $('c-error').textContent = '';
  $('clone-dialog').showModal();
};
$('clone-form').onsubmit = async (e) => {
  e.preventDefault();
  const linked = document.querySelector('input[name=c-type]:checked').value === 'linked';
  const password = await vmPassword(current(), 'De kloon blijft versleuteld met hetzelfde wachtwoord.');
  if (password === undefined) return;
  try {
    const vm = await busy(linked ? 'Gekoppelde kloon maken…' : 'Volledige kopie maken…',
      invoke('clone_vm', { id: selected, name: $('c-name').value.trim(), linked, password }));
    $('clone-dialog').close();
    selected = vm.id;
    toast(`"${vm.name}" gemaakt`);
    refresh();
  } catch (err) {
    $('c-error').textContent = String(err);
  }
};

// ---------- Importeren ----------
let importPath = null;
const KIND_LABEL = { ova: 'OVA-pakket', ovf: 'OVF', virtualbox: 'VirtualBox-machine', vmware: 'VMware-machine', disk: 'Losse schijf' };
let importing = false; // tijdens een import geen tweede import starten
$('btn-import').onclick = async () => {
  if (importing) return;
  if (!T.dialog?.open) { toast('Bestandskiezer niet beschikbaar', true); return; }
  const p = await T.dialog.open({
    filters: [
      { name: 'Virtuele machines', extensions: ['ova', 'ovf', 'vbox', 'vmx', 'vdi', 'vmdk', 'vhd', 'vhdx', 'qcow2', 'img', 'raw'] },
      { name: 'Alle bestanden', extensions: ['*'] },
    ],
  });
  if (!p) return;
  let plan;
  try { plan = await busy('Bestand bekijken…', call('inspect_import', { path: p })); } catch { return; }
  importPath = p;
  $('i-source').textContent = p;
  const rows = [
    ['Bron', KIND_LABEL[plan.kind] ?? plan.kind],
    ['Naam', plan.name],
    ['CPU\'s', plan.cpus ?? 'standaard'],
    ['Geheugen', plan.memory_mb ? `${plan.memory_mb} MB` : 'standaard'],
    ['Firmware', plan.uefi ? 'UEFI' : 'BIOS'],
    ['Systeem', { windows: 'Windows', linux: 'Linux', other: 'onbekend' }[plan.family]],
    ['Schijf', plan.disks[0] ?? '(geen gevonden)'],
  ];
  $('i-plan').innerHTML = rows.map(([k]) => `<dt>${k}</dt><dd></dd>`).join('');
  $('i-plan').querySelectorAll('dd').forEach((dd, i) => (dd.textContent = rows[i][1]));
  const STATUS = { native: 'Native', adapted: 'Aangepast', conditional: 'Voorwaardelijk', unsupported: 'Niet ondersteund' };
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
  // Het importscherm meteen sluiten: alleen de kleine voortgangsmelding blijft staan.
  const name = $('i-name').value.trim();
  importing = true;
  $('i-go').disabled = true;
  $('btn-import').disabled = true;
  $('import-dialog').close();
  let vm;
  try {
    vm = await busy('Importeren en schijf omzetten… (kan even duren bij grote schijven)',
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
  toast(`"${vm.name}" geïmporteerd`);
  refresh();
  runTestStart(vm);
};

// ---------- Bestanden slepen naar de uitwisselmap ----------
function dropHint(on) { $('drop-hint').classList.toggle('hidden', !on); }
if (T.event?.listen) {
  T.event.listen('tauri://drag-enter', () => { if (selected) dropHint(true); });
  T.event.listen('tauri://drag-leave', () => dropHint(false));
  T.event.listen('tauri://drag-drop', async (e) => {
    dropHint(false);
    const paths = e.payload?.paths ?? [];
    if (!selected || !paths.length) return;
    try {
      const names = await busy('Kopiëren naar de uitwisselmap…', invoke('drop_files', { id: selected, paths }));
      toast(names.length ? `${names.length} item(s) staan klaar in de VM (gedeelde map Uitwisselen)` : 'Niets gekopieerd');
    } catch (err) { toast(String(err), true); }
  });
}

// ---------- Voorkeuren: thema, layout, REST-API ----------
const PREF_KEYS = ['theme', 'accent', 'side', 'compact', 'quality', 'fps', 'autotest'];
function loadPrefs() {
  const out = { theme: 'auto', accent: 'blue', side: 'normal', compact: false, quality: 'sharp', fps: '0', autotest: true };
  try { Object.assign(out, JSON.parse(localStorage.getItem('yorvm-prefs') || '{}')); } catch { /* geen opslag: standaard */ }
  if (!['fast', 'balanced', 'sharp'].includes(out.quality)) out.quality = 'sharp'; // bv. het verwijderde testprofiel 'raw'
  return out;
}
function applyPrefs(p) {
  const r = document.documentElement;
  if (p.theme === 'auto') r.removeAttribute('data-theme'); else r.dataset.theme = p.theme;
  // Ook de titelbalk van het venster (Windows) volgt het gekozen thema.
  try { window.__TAURI__?.window?.getCurrentWindow?.().setTheme(p.theme === 'auto' ? null : p.theme).catch(() => {}); } catch { /* oude versie */ }
  r.dataset.accent = p.accent;
  r.dataset.side = p.side;
  document.body.classList.toggle('compact', !!p.compact);
}
function savePrefs(p) {
  try { localStorage.setItem('yorvm-prefs', JSON.stringify(Object.fromEntries(PREF_KEYS.map((k) => [k, p[k]])))); } catch { /* alleen niet bewaard */ }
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
  try { await navigator.clipboard.writeText($('p-api-token').value); toast('Token gekopieerd'); }
  catch { $('p-api-token').select(); toast('Selecteer het token en kopieer het met Ctrl+C'); }
};

// ---------- Toegang op afstand (deze computer als gateway) ----------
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
  try { await navigator.clipboard.writeText($('p-gw-code').value); toast('Koppelcode gekopieerd'); }
  catch { $('p-gw-code').select(); toast('Selecteer de code en kopieer met Ctrl+C'); }
};

// ---------- Externe computers (deze computer als client) ----------
async function renderRemotes() {
  $('r-hosts').replaceChildren();
  const list = await invoke('remotes_list').catch(() => []);
  if (!list.length) { $('r-hosts').innerHTML = '<p class="muted small">Nog geen externe computers.</p>'; return; }
  for (const h of list) {
    const box = document.createElement('div');
    box.className = 'card';
    box.style.marginBottom = '10px';
    const head = document.createElement('div');
    head.className = 'row';
    head.style.justifyContent = 'space-between';
    head.append(Object.assign(document.createElement('strong'), { textContent: `${h.name}` }), Object.assign(document.createElement('span'), { className: 'muted small', textContent: `${h.host}:${h.port}` }));
    const del = Object.assign(document.createElement('button'), { type: 'button', className: 'mini danger', textContent: 'Ontkoppelen' });
    del.onclick = async () => { await invoke('remote_remove', { name: h.name }).catch((e) => toast(String(e), true)); renderRemotes(); };
    head.append(del);
    const ul = document.createElement('ul');
    ul.className = 'plain-list';
    ul.innerHTML = '<li class="muted">VM\'s ophalen…</li>';
    box.append(head, ul);
    $('r-hosts').append(box);
    loadRemoteVms(h.name, ul);
  }
}
async function loadRemoteVms(name, ul) {
  let vms;
  try { vms = await invoke('remote_call', { name, method: 'GET', path: '/v1/vms' }); }
  catch (e) { ul.innerHTML = ''; ul.append(Object.assign(document.createElement('li'), { className: 'muted', textContent: `Niet bereikbaar: ${e}` })); return; }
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
      const scr = Object.assign(document.createElement('button'), { type: 'button', className: 'mini primary', textContent: 'Scherm' });
      scr.onclick = () => openRemoteScreen(name, vm);
      li.append(scr, act('Afsluiten', 'stop'));
    } else {
      li.append(act('Starten', 'start', 'mini primary'));
    }
    return li;
  }));
}
async function openRemoteScreen(name, vm) {
  const W = window.__TAURI__?.webviewWindow?.WebviewWindow;
  if (!W) { toast('Een eigen venster openen lukt niet in deze versie.', true); return; }
  const label = `scherm-r${String(name + vm.id).replace(/[^a-zA-Z0-9]/g, '')}`;
  new W(label, {
    url: `scherm.html?remote=${encodeURIComponent(name)}&vm=${encodeURIComponent(vm.id)}&n=1`,
    title: `${vm.name} op ${name}`,
    width: 1100, height: 660, minWidth: 480, minHeight: 300,
  });
}
$('btn-remote').onclick = () => { $('r-error').textContent = ''; renderRemotes(); $('remote-dialog').showModal(); };
$('r-add').onclick = async () => {
  $('r-error').textContent = '';
  try {
    await busy('Verbinden…', invoke('remote_add', { code: $('r-code').value.trim(), name: $('r-name').value.trim() }));
    $('r-code').value = ''; $('r-name').value = '';
    renderRemotes();
  } catch (e) { $('r-error').textContent = String(e); }
};

// ---------- Teststart na import ----------
async function runTestStart(vm) {
  // Standaard aan; in Voorkeuren uit te zetten. De VM zelf blijft ongewijzigd.
  if (loadPrefs().autotest === false) return;
  let r;
  try { r = await busy('Teststart… (de VM draait kort op een wegwerpkopie)', invoke('test_start_vm', { id: vm.id })); }
  catch (err) { toast(String(err), true); return; }
  $('ts-message').textContent = r.message + (r.accelerator ? ` (versneller: ${r.accelerator})` : '');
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
        await busy('Instelling aanpassen…', invoke('apply_recipe', { id: vm.id, change: rec.change }));
        toast('Aangepast. Je kunt dit terugzetten bij Instellingen.');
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

// ---------- Exporteren ----------
const EXT = { vmdk: 'vmdk', vdi: 'vdi', vhdx: 'vhdx', vhd: 'vhd', qcow2: 'qcow2', raw: 'img' };
$('t-export').onclick = () => { $('e-error').textContent = ''; $('export-dialog').showModal(); };
$('export-form').onsubmit = async (e) => {
  e.preventDefault();
  const format = $('e-format').value;
  if (!T.dialog?.save) { $('e-error').textContent = 'Opslaan-dialoog niet beschikbaar'; return; }
  const dest = await T.dialog.save({ defaultPath: `${selected}.${EXT[format]}`, filters: [{ name: format.toUpperCase(), extensions: [EXT[format]] }] });
  if (!dest) return;
  const password = await vmPassword(current(), 'Let op: de export is niet versleuteld (andere hypervisors kunnen dat niet lezen).');
  if (password === undefined) return;
  try {
    await busy('Exporteren…', invoke('export_vm', { id: selected, format, dest, password }));
    $('export-dialog').close();
    toast(`Geëxporteerd naar ${dest}`);
  } catch (err) {
    $('e-error').textContent = String(err);
  }
};

// ---------- Schijf controleren ----------
$('t-check').onclick = async () => {
  let r;
  const password = await vmPassword(current());
  if (password === undefined) return;
  try { r = await busy('Schijf controleren…', call('check_disk', { id: selected, repair: false, password })); } catch { return; }
  if (r.ok) { toast(r.message); return; }
  if (await confirmBox(`${r.message}\n\nNu herstellen? (Maak bij twijfel eerst een export als back-up.)`)) {
    const fixed = await busy('Schijf herstellen…', call('check_disk', { id: selected, repair: true, password }));
    toast(fixed.message, !fixed.ok);
  }
};

// ---------- Scherm in de app (noVNC) + klembord ----------
let rfb = null;
let rfbKey = null; // "<vm-id>:<ws-poort>"

function updateScreen(vm) {
  const vnc = vm?.running ? vm.runtime?.vnc : null;
  $('screen-card').classList.toggle('hidden', !vnc);
  const key = vnc ? `${vm.id}:${vnc.ws_port}` : null;
  if (key === rfbKey) return;
  if (rfb) { try { rfb.disconnect(); } catch { /* al dicht */ } }
  rfb = null;
  rfbKey = key;
  $('screen').replaceChildren();
  updateExtraScreens(null, null);
  if (seamless.vm && seamless.vm !== vm?.id) seamlessStop();
  if (full.vm && full.vm !== vm?.id) fullStop();
  if (!vnc) { if (seamless.vm) seamlessStop(); if (full.vm) fullStop(); return; }

  $('screen-status').textContent = 'Verbinden…';
  rfb = new RFB($('screen'), `ws://127.0.0.1:${vnc.ws_port}`, { credentials: { password: vnc.password } });
  rfb.scaleViewport = true;
  applyScreenQuality();
  meterAttach();
  // Resolutie van de VM laten meeschalen met het venster (SetDesktopSize).
  // Tijdens Seamless nooit: dan volgt de VM je werkgebied, en het (verkleinde)
  // hoofdvenster zou de VM anders klein maken terwijl je erin werkt (F55).
  rfb.resizeSession = !!vm.auto_resize && !full.vm;
  roundGuestSize(rfb, vm);
  rfb.focusOnClick = true;
  rfb.addEventListener('connect', () => { $('screen-status').textContent = 'Verbonden'; if (full.vm) fullMatchScreen(); else refitScreen(); });
  rfb.addEventListener('disconnect', () => {
    $('screen-status').textContent = 'Verbinding verbroken';
    if (rfbKey === key) { rfb = null; rfbKey = null; }
  });
  rfb.addEventListener('credentialsrequired', () => rfb.sendCredentials({ password: vnc.password }));
  updateExtraScreens(vm, vnc);
  rfb.addEventListener('clipboard', (e) => {
    $('clip-text').value = e.detail.text;
    // Automatisch naar het klembord van je eigen pc (alleen als gedeeld klembord aan staat).
    if (current()?.clipboard) hostClip(e.detail.text);
    else $('clip-panel').classList.remove('hidden');
  });
}
// ---------- Vensters lostrekken (seamless) ----------
// De VM blijft gewoon in het scherm van YorVM staan. Je trekt er een
// programmavenster uit: dat wordt een eigen venster op je bureaublad, dat je
// vrij kunt verplaatsen. Het toont het stuk van het VM-scherm waar dat venster
// staat. Sluit je het (of klik je op Terugsturen), dan is het weer alleen in de VM.
// De agent in de VM meldt waar de vensters staan.
const seamless = { vm: null, timer: null, wins: new Map(), busy: false, known: new Set(), lastIds: new Set() };
// Waarom YorVM geen vensters van de VM krijgt: Windows en Linux hebben een
// andere oorzaak (Linux: alleen een X11-sessie meldt vensters, F60).
function noWindowsMsg(vm) {
  if (vm && !vm.windows_guest) {
    return 'Seamless en Venster lostrekken werken in Linux alleen in een X11-sessie. GNOME in Ubuntu 25.10 en nieuwer draait alleen op Wayland. Installeer in de VM een bureaublad met X11 (sudo apt install xfce4), herstart en kies bij het inlogscherm via het tandwiel "Xfce Session". Uitleg: docs/LINUX-GUEST.md.';
  }
  return 'YorVM krijgt geen vensters van de VM door. Voer in de VM "Controleer YorVM.cmd" uit om te zien wat ontbreekt.';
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
// Alleen echte programmavensters: met titel, niet de taakbalk van de VM.
function pullable(g) {
  return g.title && !g.p && !g.o && !/^(Taakbalk|Taskbar|Program Manager)$/i.test(g.title) && g.w >= 80 && g.h >= 60;
}
// Dialoogvensters (Openen, Opslaan) en menu's van een losgetrokken programma
// horen erbij: eigen venster van het programma, of een titelloos venster dat
// over het programma valt (menu, keuzelijst).
// Een titelloos venster zonder eigenaar telt alleen als het pas na het
// lostrekken verscheen en niet groter is dan het programma: Windows heeft
// altijd onzichtbare titelloze vensters (b.v. over het hele scherm) die anders
// als groot venster over YorVM kwamen te liggen en de klikken opvingen (F54).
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
    // Hoofdvensters (zelf losgetrokken) bijwerken.
    for (const [id, o] of seamless.wins) {
      if (o.parent) continue;
      const g = byId.get(id);
      // Pas sluiten als het venster 1,5 s weg blijft: een enkele lijst zonder
      // het venster (b.v. even te veel vensters in de VM) mag het niet sluiten (F56).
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
      try { const f = await o.w.scaleFactor(); const p = await o.w.outerPosition(); o.host = { x: p.x / f, y: p.y / f }; } catch { /* venster weg */ }
    }
    const parents = new Map([...seamless.wins].filter(([, o]) => !o.parent).map(([id, o]) => [id, o.g]));
    // Dialogen en menu's: mee tonen, op dezelfde plek tegenover het programma.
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
// Terug in de VM slepen: sleep je een losgetrokken venster van buiten het
// VM-scherm naar het VM-scherm in YorVM en laat je het daar los, dan gaat het
// terug. Stilstaan boven YorVM doet niets: alleen een sleepbeweging telt.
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
    const cx = p.x + sz.width / 2, ty = p.y + 12 * f; // midden van de titelbalk
    const inside = cx > box.l && cx < box.r && ty > box.t && ty < box.b;
    const pos = `${p.x},${p.y}`;
    if (o.lastPos === undefined || Date.now() - (o.born || 0) < 1500) { o.lastPos = pos; o.restInside = undefined; continue; }
    if (pos !== o.lastPos) {
      if (!o.drag) o.drag = { from: o.restInside, at: Date.now() };
      o.drag.at = Date.now();
    } else if (!o.drag) {
      o.restInside = inside; // stilstaand: hier begint een volgende sleep
    } else if (Date.now() - o.drag.at > 300) {
      // Slepen gestopt: binnen het VM-scherm en begonnen buiten = terugsturen.
      const back = inside && o.drag.from === false;
      o.drag = null;
      o.restInside = inside;
      if (back) {
        o.w.close().catch(() => {});
        seamless.wins.delete(id);
        toast(`"${o.g.title}" staat weer alleen in de VM.`);
      }
    }
    o.lastPos = pos;
  }
}
function seamlessPull(vmId, g) {
  const W = window.__TAURI__?.webviewWindow?.WebviewWindow;
  if (!W) { toast('Vensters lostrekken werkt niet in deze versie.', true); return; }
  if (full.vm) fullStop();
  if (seamless.vm && seamless.vm !== vmId) seamlessStop(false);
  if (seamless.wins.has(g.id)) { seamless.wins.get(g.id).w.setFocus().catch(() => {}); return; }
  const label = seamlessLabel(vmId, g.id);
  // Zonder eigen rand: de titelbalk en knoppen die je ziet zijn die van het
  // programma in de VM zelf, en ze werken ook zo (sluiten sluit het programma,
  // maximaliseren vult het VM-scherm). Slepen aan die titelbalk verplaatst het
  // venster op je eigen bureaublad (zie seamless.js).
  const w = new W(label, {
    url: `seamless.html?vm=${encodeURIComponent(vmId)}&x=${g.x}&y=${g.y}&t=${encodeURIComponent(g.title)}`,
    title: g.title, width: g.w, height: g.h, resizable: false, decorations: false, visible: false,
  });
  // Op een plek buiten YorVM neerzetten (ander scherm of ernaast); is er geen
  // plek, dan gaat YorVM zelf opzij zodat het venster echt los op je bureaublad staat.
  w.once('tauri://created', async () => {
    let free = true;
    try { free = await invoke('seamless_place', { source: 'main', target: label, w: g.w, h: g.h }); } catch { /* standaardplek */ }
    await w.show().catch(() => {});
    w.setFocus().catch(() => {});
    if (!free) window.__TAURI__?.window?.getCurrentWindow?.().minimize().catch(() => {});
  });
  w.once('tauri://destroyed', () => { seamless.wins.delete(g.id); updateSeamlessButton(); });
  w.once('tauri://error', (e) => toast(`Venster lostrekken mislukt: ${e.payload}`, true));
  seamless.wins.set(g.id, { w, g, born: Date.now() });
  // Vensters die er al waren bij het eerste lostrekken zijn geen menu's of
  // dialogen van het programma.
  if (![...seamless.wins.values()].some((o) => !o.parent && o.g.id !== g.id)) seamless.known = new Set([...seamless.lastIds].filter((id) => id !== g.id));
  seamless.vm = vmId;
  if (!seamless.timer) seamless.timer = setInterval(seamlessTick, 50);
  updateSeamlessButton();
}
function updateSeamlessButton() {
  const n = [...seamless.wins.values()].filter((o) => !o.parent).length;
  $('s-seamless').classList.toggle('on', n > 0);
  $('s-seamless').textContent = n ? `Venster lostrekken (${n})` : 'Venster lostrekken';
}
// Alle losgetrokken vensters terugsturen.
function seamlessStop(reconnect = true) {
  clearInterval(seamless.timer);
  seamless.timer = null;
  for (const o of seamless.wins.values()) o.w.close().catch(() => {});
  seamless.wins.clear();
  seamless.vm = null;
  updateSeamlessButton();
  if (reconnect) reconnectScreen();
}
// Scherm in de app opnieuw verbinden (na lostrekken of seamless), zodat beeld,
// muis en resolutie zeker weer van dit venster zijn.
function reconnectScreen() {
  releaseCapture();
  const vm = current();
  if (rfb && vm?.running) {
    try { rfb.disconnect(); } catch { /* al dicht */ }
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
    if (!wins.length) list.append(Object.assign(document.createElement('p'), { className: 'muted', textContent: 'Er staat geen programmavenster open in de VM.' }));
    for (const g of wins) {
      const out = seamless.wins.has(g.id);
      const row = document.createElement('div');
      row.className = 'row pull-row';
      row.append(Object.assign(document.createElement('span'), { textContent: g.title, className: 'grow' }));
      const b = Object.assign(document.createElement('button'), { type: 'button', className: out ? 'mini' : 'mini primary', textContent: out ? 'Terugsturen' : 'Lostrekken' });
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

// ---------- Seamless (hele VM, zoals VirtualBox) ----------
// Het bureaublad van de VM verdwijnt: alle vensters van de VM (en de taakbalk
// van de VM) staan tussen je eigen vensters. Opbouw: EEN venster over je
// werkgebied met het hele scherm van de VM op ware grootte, en Windows snijdt
// dat venster uit in de vorm van de VM-vensters (SetWindowRgn). Buiten die
// vorm bestaat het venster niet: daar zie en klik je je eigen bureaublad.
// Beeld en vorm zitten in hetzelfde venster en hetzelfde coordinatenstelsel:
// er kan niets tegenover elkaar verschuiven en de muis klopt vanzelf.
const full = { vm: null, timer: null, overlay: null, label: null, key: null, busy: false, seen: false, started: 0 };
function fullLabel(vmId) { return `scherm-seamless${String(vmId).replace(/[^a-zA-Z0-9]/g, '')}`; }
// De VM krijgt de maat van je werkgebied (scherm zonder je eigen taakbalk),
// zodat haar taakbalk net boven de jouwe staat.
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
  if (!W) { toast('Seamless werkt niet in deze versie.', true); return; }
  if (seamless.vm) seamlessStop(false); // losgetrokken vensters eerst terug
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
  // Positie en maat rekent de kern uit (fysieke pixels van het scherm waarop
  // YorVM staat); de VM krijgt de logische maat van dat werkgebied.
  full.overlay.once('tauri://created', async () => {
    try { full.size = await invoke('seamless_cover', { source: 'main', target: full.label }); } catch { full.size = null; }
    if (full.vm !== vmId) return;
    if (!full.size) { toast('Seamless kon het scherm niet bepalen.', true); fullStop(); return; }
    fullMatchScreen();
    setTimeout(fullMatchScreen, 1500);
    full.created = true;
  });
  full.overlay.once('tauri://destroyed', () => { if (full.vm === vmId) fullStop(); });
  full.overlay.once('tauri://error', (e) => { toast(`Seamless kon niet starten: ${e.payload}`, true); fullStop(); });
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
      toast('Seamless werkt nu alleen als YorVM op Windows draait. Gebruik hier "Venster lostrekken".', true);
      return;
    }
    if (!full.seen) {
      full.seen = true;
      full.overlay?.show().catch(() => {});
      toast('Seamless staat aan. Uitzetten: open YorVM via de taakbalk en klik op Seamless uit.');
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
  // Scherm in de app opnieuw verbinden: de resolutie volgt dan weer het vak.
  reconnectScreen();
}
$('s-full-seamless').onclick = () => (full.vm ? fullStop() : fullStart());
$('seamless-off')?.addEventListener('click', () => fullStop());

// ---------- Extra schermen (scherm 2 en verder) ----------
// Elk extra scherm heeft een eigen VNC-server in QEMU (eigen uitgang van de
// virtio-GPU). In de app staan ze naast elkaar onder het eerste scherm; met
// "Eigen venster" opent het scherm in een apart venster, dat je naar een andere
// monitor kunt slepen. Sluit je dat venster, dan komt het scherm terug in de app.
const extraTiles = new Map(); // nummer -> { rfb, el }
let extraVm = null;
const detached = new Map(); // "<vm-id>:<nummer>" -> venster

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
    for (const t of extraTiles.values()) { try { t.rfb?.disconnect(); } catch { /* al dicht */ } }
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
    el.innerHTML = `<div class="extra-bar"><span class="muted small">Scherm ${n}</span><span class="row"><select class="mini" data-act="mode" title="Zoals bij een echte pc met meerdere monitors. Werkt in een grafisch bureaublad met de YorVM-hulpprogramma's in de VM (installeer-linux.sh); in een tekstconsole tonen alle schermen hetzelfde."><option value="extend">Uitbreiden</option><option value="mirror">Dupliceren</option><option value="off">Uit</option></select><button class="mini" data-act="detach">Eigen venster</button></span></div><div class="extra-view screen"></div><div class="extra-away muted small hidden">Scherm ${n} staat in een eigen venster. <button class="mini" data-act="attach">Terughalen</button></div>`;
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
      if (!inApp && tile.rfb) { try { tile.rfb.disconnect(); } catch { /* al dicht */ } tile.rfb = null; el.querySelector('.extra-view').replaceChildren(); }
      fitScreens();
    };
    const sel = el.querySelector('[data-act=mode]');
    sel.value = vm.screen_modes?.[n - 2] ?? 'extend';
    sel.onchange = async () => {
      try {
        const updated = await invoke('set_screen_mode', { id: vm.id, screen: n, mode: sel.value });
        vm.screen_modes = updated.screen_modes;
        const what = { extend: 'eigen bureaublad (uitgebreid)', mirror: 'hetzelfde als scherm 1', off: 'uit' }[sel.value];
        toast(`Scherm ${n}: ${what}.`);
      } catch (e) { toast(String(e), true); sel.value = vm.screen_modes?.[n - 2] ?? 'extend'; }
    };
    el.querySelector('[data-act=detach]').onclick = () => openScreenWindow(vm, n, () => show(true)).then((ok) => { if (ok) show(false); });
    el.querySelector('[data-act=attach]').onclick = () => { try { detached.get(key)?.close(); } catch { /* al dicht */ } };
    show(!detached.has(key));
  });
}
// Alle schermen in de app moeten zichtbaar zijn zonder te scrollen: met extra
// schermen in de app staan ze naast elkaar en worden ze kleiner.
function fitScreens() {
  const inApp = [...extraTiles.values()].filter((t) => t.rfb).length;
  const row = $('screens-row');
  // 2 schermen naast elkaar, 3 of 4 in een vierkant (2 x 2).
  const n = inApp + 1;
  const cols = n <= 2 ? n : 2;
  const rows = Math.ceil(n / cols);
  row.classList.toggle('multi', inApp > 0);
  row.style.gridTemplateColumns = inApp > 0 ? `repeat(${cols}, minmax(0, 1fr))` : '';
  row.style.setProperty('--rows', String(rows));
  // Bij 3 schermen: scherm 1 groot over de hele breedte, de twee andere klein eronder.
  const tiles = [...extraTiles.values()].filter((t) => t.rfb).map((t) => t.el);
  const cells = [$('screen'), ...tiles];
  cells.forEach((c) => { c.style.gridColumn = ''; });
  if (n === 3) cells[0].style.gridColumn = '1 / -1';
}
async function openScreenWindow(vm, n, onClose) {
  const W = window.__TAURI__?.webviewWindow?.WebviewWindow;
  if (!W) { toast('Een eigen venster openen lukt niet in deze versie.'); return false; }
  const key = `${vm.id}:${n}`;
  const label = screenLabel(vm.id, n);
  const w = new W(label, {
    url: `scherm.html?vm=${encodeURIComponent(vm.id)}&n=${n}`,
    title: `${vm.name} · scherm ${n}`,
    width: 1100, height: 660, minWidth: 480, minHeight: 300,
  });
  w.once('tauri://error', (e) => { detached.delete(key); onClose(); toast(`Venster openen mislukte: ${e.payload ?? e}`); });
  w.once('tauri://destroyed', () => { detached.delete(key); onClose(); });
  detached.set(key, w);
  return true;
}

// Klembord automatisch gelijk houden: VM -> pc zodra je in de VM kopieert,
// pc -> VM zodra je naar het VM-scherm gaat (focus), zodat plakken gewoon werkt.
let lastClip = '';
let hostSeen = null; // laatste tekst op het pc-klembord die we al kennen (gelezen of zelf geschreven)
async function hostClip(text) {
  if (!text || text === lastClip) return;
  lastClip = text;
  hostSeen = text; // dit schreven we zelf naar het pc-klembord: zo telt een latere kopie van andere tekst wel als nieuw
  try { await navigator.clipboard.writeText(text); }
  catch { $('clip-panel').classList.remove('hidden'); } // geen toegang: het veld blijft als vangnet
}
async function pushHostClip() {
  const vm = current();
  if (!rfb || !vm?.clipboard) return;
  try {
    const text = await navigator.clipboard.readText();
    if (text === hostSeen) return; // pc-klembord is niet veranderd: niets overschrijven (ook geen handmatig verstuurde tekst)
    hostSeen = text;
    if (text && text !== lastClip) { lastClip = text; rfb.clipboardPasteFrom(text); }
  } catch { /* geen toegang tot het klembord van de pc: handmatig veld blijft werken */ }
}
$('screen').addEventListener('mouseenter', pushHostClip);
$('screen').addEventListener('focusin', pushHostClip);
window.addEventListener('focus', pushHostClip);
// Beeldprofiel: lokaal is bandbreedte geen probleem, dus kiezen we tussen
// weinig CPU/vertraging (snel) en maximale scherpte (scherp).
const QUALITY = {
  fast: { q: 3, c: 0 },
  balanced: { q: 6, c: 1 },
  sharp: { q: 9, c: 2 },
};
// Een profiel zonder compressie (Raw) is getest op 13 nov. 2026 en was trager: zie docs/VLOEIEND-BEELD.md.
// Beeldsnelheid vastzetten: noVNC vraagt na elk beeld om het volgende. Door die
// vraag op een vaste maat te sturen (bijv. elke 33 ms voor 30 fps) krijg je een
// gelijkmatig tempo in plaats van pieken en dalen. Het kan niet sneller dan de
// VM zelf tekent: een instelling van 60 geeft 60 als de VM dat haalt.
let fpsCap = 0;
// Het verzoekritme laten we aan noVNC (na elk beeld meteen het volgende): dat haalt de
// VM zo snel als hij levert. Alleen het TEKENEN zetten we op een vast raster. Een eigen
// verzoekklok bleek de VM-kant (QEMU) te vertragen (gemeten: 45 fps werd 22 fps).
let drawPending = null;
let rafId = 0;
function stopTicker() { cancelAnimationFrame(rafId); rafId = 0; }
// De klok is requestAnimationFrame (loopt gelijk met het scherm). setTimeout is op
// Windows te grof (ongeveer 15 ms stappen) en gaf zwabberend tempo.
function startTicker() {
  stopTicker();
  if (!fpsCap) {
    if (drawPending) { const f = drawPending; drawPending = null; f(); }
    return;
  }
  let nextDraw = 0;
  let lastT = 0;
  let period = 1000 / 60; // gemeten tijd tussen twee schermbeelden van de pc (60, 120, 144 Hz ...)
  const loop = (t) => {
    if (!fpsCap) return;
    const iv = 1000 / fpsCap;
    const d = t - lastT;
    if (lastT && d > 0 && d < 100) period += (d - period) * 0.1;
    lastT = t;
    // Tekenen op het raster van het doel; na een stilstand opnieuw uitlijnen (geen inhaalstoot).
    // Speling van een half schermbeeld: het schermmoment dat het dichtst bij het raster
    // ligt telt. Met 1 ms speling viel een moment dat net te vroeg kwam af, en dat
    // kostte telkens een beeld (gemeten: 27 in plaats van 30 fps).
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

// ---------- Meting: fps, gegevens per seconde en reactietijd ----------
// Telt klaar-gekomen beeldupdates (flip), ontvangen bytes en de tijd tussen
// een toets/muisklik van jou en het eerstvolgende nieuwe beeld.
const meter = { on: false, frames: 0, bytes: 0, busy: 0, lat: [], pending: 0, t0: 0, log: [], timer: null };
function median(a) { const b = [...a].sort((x, y) => x - y); return b.length ? b[Math.floor(b.length / 2)] : 0; }
function pct95(a) { const b = [...a].sort((x, y) => x - y); return b.length ? b[Math.min(b.length - 1, Math.floor(b.length * 0.95))] : 0; }
function meterAttach() {
  meter.frames = 0; meter.bytes = 0; meter.lat = []; meter.pending = 0;
  const d = rfb._display;
  const flip = d.flip.bind(d);
  d.flip = (fromQueue) => {
    // Alleen echte beelden tellen. Staat er nog werk in de wachtrij van noVNC (b.v. een
    // JPEG die nog uitgepakt wordt), dan zet noVNC deze flip in de wachtrij en komt hij
    // later opnieuw langs met fromQueue. Zonder deze controle telde zo'n beeld dubbel.
    if (fromQueue || !d.pending()) {
      meter.frames++;
      if (meter.pending) { meter.lat.push(performance.now() - meter.pending); meter.pending = 0; }
    }
    return flip(fromQueue);
  };
  // Tekenen op vaste maat: na een haper levert de VM soms meerdere beelden tegelijk
  // aan. Die laten we niet in een stoot tekenen maar op het ingestelde tempo
  // (de laatste stand wordt altijd getekend, er gaat geen beeld verloren).
  const counted = d.flip;
  drawPending = null;
  d.flip = (fromQueue) => {
    if (!fpsCap || fromQueue) return counted(fromQueue);
    drawPending = () => counted(); // de ticker tekent dit op het eerstvolgende rasterpunt
  };
  const ws = rfb._sock?._websocket;
  if (ws) ws.addEventListener('message', (e) => { meter.bytes += e.data.byteLength ?? e.data.length ?? 0; });
  // JS-last: tijd die noVNC per seconde besteedt aan ontleden, decoderen en tekenen.
  // Dicht bij 100% = JavaScript is de rem; laag = de rem zit bij QEMU of het transport.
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
  const line = `${fps.toFixed(0)} fps · ${mbs.toFixed(2)} MB/s · JS ${js.toFixed(0)}% · reactie ${lat.length ? `${median(lat).toFixed(0)} ms (p95 ${pct95(lat).toFixed(0)})` : '-'} · ${canvas ? `${canvas.width}x${canvas.height}` : 'geen beeld'} · profiel ${loadPrefs().quality} · doel ${fpsCap ? `${fpsCap} fps` : 'onbeperkt'}`;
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
  try { await navigator.clipboard.writeText(meter.log.slice(-60).join('\n')); toast('Laatste 60 metingen gekopieerd'); }
  catch { toast('Kopiëren lukte niet', true); }
};

// Bij elke wijziging van de venstergrootte (of van het schermvak) de schaal
// opnieuw berekenen en, als dat aan staat, de VM om de nieuwe resolutie vragen.
let refitTimer = null;
function refitScreen() {
  if (full.vm) return; // tijdens seamless volgt de VM je werkgebied
  clearTimeout(refitTimer);
  refitTimer = setTimeout(() => {
    if (!rfb) return;
    const vm = current();
    rfb.scaleViewport = true;
    if (vm?.auto_resize) { rfb.resizeSession = false; rfb.resizeSession = true; }
    showScreenSize();
  }, 250);
}
// Linux-tekstconsole: een hoogte die geen veelvoud van de letterhoogte (16) is,
// geeft een half afgesneden onderste regel (F59). Daarom vraagt YorVM bij een
// Linux-VM een breedte in stappen van 8 en een hoogte in stappen van 16.
// Windows-VM's krijgen precies de maat van het vak.
function roundGuestSize(r, vm) {
  if (!r || vm?.windows_guest) return;
  const proto = Object.getPrototypeOf(r)._requestRemoteResize;
  r._requestRemoteResize = function () {
    if (full.vm) return proto.call(this); // seamless rekent zelf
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
  if (!rfb || !canvas || !$('screen-status').textContent.startsWith('Verbonden')) return;
  $('screen-status').textContent = `Verbonden · VM ${canvas.width}x${canvas.height} · vak ${Math.round(box.clientWidth)}x${Math.round(box.clientHeight)}`;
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
          cb.checked ? `${d.name} → VM` : `${d.name} terug naar je computer`);
      } catch { cb.checked = !cb.checked; }
    };
    li.append(cb, Object.assign(document.createElement('span'), { textContent: `${d.name} (${hex4(d.vendor_id)}:${hex4(d.product_id)})` }));
    return li;
  }) : [Object.assign(document.createElement('li'), { className: 'muted', textContent: 'Geen USB-apparaten gevonden.' })]));
  if (!vm.runtime?.usb_host) toast('Deze QEMU-build ondersteunt geen USB-doorgifte', true);
};
$('clip-send').onclick = async () => {
  if (!rfb) return;
  lastClip = $('clip-text').value;
  try { hostSeen = await navigator.clipboard.readText(); } catch { /* geen toegang */ }
  rfb.clipboardPasteFrom(lastClip);
  toast('Naar het klembord van de VM gestuurd');
};
$('clip-copy').onclick = async () => {
  try { await navigator.clipboard.writeText($('clip-text').value); toast('Gekopieerd'); }
  catch { $('clip-text').select(); document.execCommand('copy'); toast('Gekopieerd'); }
};

// ---------- Gedeelde mappen: hoe open je ze in de VM ----------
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
    const h = Object.assign(document.createElement('b'), { textContent: sh.name + (sh.read_only ? ' (alleen-lezen)' : '') });
    box.append(h);
    const add = (label, code) => {
      box.append(Object.assign(document.createElement('div'), { className: 'muted small', textContent: label }));
      box.append(Object.assign(document.createElement('code'), { textContent: code }));
    };
    if (sh.mount_9p) add('Linux (snelst):', sh.mount_9p);
    if (sh.webdav_url) {
      add('Windows (opdrachtprompt):', `net use * "${sh.webdav_url}" /persistent:yes`);
      add('Linux / macOS (bestandsbeheer → verbinden met server):', sh.webdav_url.replace('http://', 'dav://'));
    }
    if (!sh.mount_9p && !sh.webdav_url) add('', 'Niet bereikbaar: geef de VM een NAT-netwerkkaart (of een NAT-YorNet).');
    return box;
  }));
}

// ---------- Instellingen: netwerkkaarten, USB, mappen ----------
let bridges = { options: [], help: '' };
function nicOptions() {
  return [
    ['nat', 'NAT (internet via deze computer)'],
    ['none', 'Niet aangesloten'],
    ...yornets.map((n) => [`yornet:${n.id}`, `${n.name} (${n.subnet}/${n.prefix})`]),
    ...bridges.options.map((b) => [`bridged:${b.value}`, `Bridged: ${b.label}${b.ready ? '' : ' (nog niet klaar, zie uitleg)'}`]),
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
  tr.innerHTML = '<td class="nic-no"></td><td></td><td class="mono nic-mac"></td><td><button type="button" class="mini danger">Wis</button></td>';
  tr.children[1].append(sel);
  tr.querySelector('button').onclick = () => { tr.remove(); renumberNics(); };
  return tr;
}
function renumberNics() {
  [...$('nic-rows').children].forEach((tr, i) => {
    tr.querySelector('.nic-no').textContent = i + 1;
    tr.querySelector('.nic-mac').textContent = i === 0 ? 'automatisch, vast per VM' : '';
  });
  $('nic-add').disabled = $('nic-rows').children.length >= 8;
}
$('nic-add').onclick = () => { $('nic-rows').append(nicRow('nat')); renumberNics(); };
const nicValues = () => [...$('nic-rows').querySelectorAll('.nic-mode')].map((s) => parseNet(s.value));

async function loadUsbSettings(v) {
  $('usb-rows').innerHTML = '<li class="muted">Apparaten zoeken…</li>';
  const r = await invoke('host_usb').catch(() => ({ devices: [], help: '' }));
  $('usb-help').textContent = r.help;
  const chosen = new Map(v.usb_devices.map((d) => [`${d.vendor_id}:${d.product_id}`, d]));
  const all = [...r.devices];
  for (const d of v.usb_devices) {
    if (!all.some((x) => x.vendor_id === d.vendor_id && x.product_id === d.product_id)) all.push({ ...d, name: `${d.name || 'Apparaat'} (nu niet aangesloten)` });
  }
  $('usb-rows').replaceChildren(...(all.length ? all.map((d) => {
    const li = document.createElement('li');
    const cb = Object.assign(document.createElement('input'), {
      type: 'checkbox',
      checked: chosen.has(`${d.vendor_id}:${d.product_id}`),
      value: JSON.stringify({ vendor_id: d.vendor_id, product_id: d.product_id, name: d.name.replace(' (nu niet aangesloten)', '') }),
    });
    li.append(cb, Object.assign(document.createElement('span'), { textContent: `${d.name} (${hex4(d.vendor_id)}:${hex4(d.product_id)})` }));
    return li;
  }) : [Object.assign(document.createElement('li'), { className: 'muted', textContent: 'Geen USB-apparaten gevonden.' })]));
}

async function loadPciSettings(v) {
  $('pci-rows').innerHTML = '<li class="muted">Apparaten zoeken…</li>';
  const r = await invoke('host_pci').catch(() => ({ available: false, iommu: false, devices: [], help: '' }));
  const chosen = new Set((v.pci_devices ?? []).map((d) => d.address));
  $('pci-help').textContent = r.help;
  $('pci-bind').classList.add('hidden');
  if (!r.available) {
    // Op een andere host toch tonen wat er gekozen is, zodat het niet stilletjes verdwijnt.
    $('pci-rows').replaceChildren(Object.assign(document.createElement('li'), { className: 'muted', textContent: 'Kan hier niet: PCI-doorgifte hangt af van je computer (de host), niet van het systeem in de VM. Op Windows en macOS kan QEMU geen apparaat doorgeven. Draait je computer zelf Linux, dan kan het wel, ook naar een Windows- of Linux-VM.' }));
    for (const d of v.pci_devices ?? []) {
      const li = document.createElement('li');
      const cb = Object.assign(document.createElement('input'), { type: 'checkbox', checked: true, value: JSON.stringify(d) });
      li.append(cb, Object.assign(document.createElement('span'), { textContent: `${d.name || 'PCI-apparaat'} (${d.address})` }));
      $('pci-rows').append(li);
    }
    return;
  }
  if (!r.iommu) {
    $('pci-rows').replaceChildren(Object.assign(document.createElement('li'), { className: 'muted', textContent: 'De IOMMU staat uit. Zet VT-d of AMD-Vi aan in het BIOS/UEFI en voeg intel_iommu=on of amd_iommu=on toe aan de kernelregel.' }));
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
      textContent: d.ready ? 'Klaar om door te geven.' : `${d.problem ?? ''}${d.group_members.length ? ` Zelfde groep: ${d.group_members.join(', ')}.` : ''}`,
    });
    text.append(head, sub);
    if (!d.ready && d.iommu_group != null && (d.class >> 8) !== 0x0604) {
      const b = Object.assign(document.createElement('button'), { type: 'button', className: 'mini', textContent: 'Toon commando' });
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
    <td><input class="sh-name" required pattern="[A-Za-z0-9_\\-]{1,31}" placeholder="documenten"></td>
    <td><span class="row"><input class="sh-path" required><button type="button" class="mini sh-browse">…</button></span></td>
    <td><input class="sh-ro" type="checkbox"></td>
    <td><button type="button" class="mini danger sh-del">Wis</button></td>`;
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

// ---------- Versleuteling ----------
$('t-crypt').onclick = async () => {
  const vm = current();
  if (!vm.encrypted) {
    if (!(await confirmBox(`"${vm.name}" versleutelen?\n\n• De hele schijf wordt omgezet (kan even duren).\n• Snapshots moeten eerst verwijderd zijn.\n• Vergeet je het wachtwoord, dan is de VM niet meer te openen.`))) return;
    const pw = await askPassword({ title: 'Nieuw wachtwoord', text: 'Kies een sterk wachtwoord. YorVM bewaart het nergens.', confirm: true });
    if (!pw) return;
    await busy('Schijf versleutelen…', call('set_encryption', { id: vm.id, encrypt: true, password: pw }, 'VM is nu versleuteld'));
  } else {
    const pw = await askPassword({ title: 'Versleuteling uitzetten', text: 'Geef het huidige wachtwoord. De schijf wordt daarna onversleuteld bewaard.' });
    if (!pw) return;
    await busy('Schijf ontsleutelen…', call('set_encryption', { id: vm.id, encrypt: false, password: pw }, 'Versleuteling uitgezet'));
  }
  refresh();
};

// ---------- YorNet-editor ----------
let netSel = null;
const KIND = { nat: 'NAT', 'host-only': 'Host-only', segment: 'Segment' };
async function renderNets() {
  await loadNets();
  $('net-rows').replaceChildren(...yornets.map((n) => {
    const tr = document.createElement('tr');
    tr.className = n.id === netSel ? 'sel' : '';
    const st = n.status.running ? `actief · ${Math.max(0, n.status.connections - (n.status.router ? 1 : 0))} VM('s)` : 'uit';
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
    ? 'Geen router: geef de VM\'s zelf een vast IP-adres in dit subnet.'
    : `Gateway/DNS ${n.gateway} · masker ${n.netmask} · DHCP vanaf ${n.dhcp_start}. Je computer bereikt VM's via port forwarding.`;
  $('ne-delete').disabled = n.used_by.length > 0;
  $('ne-delete').title = n.used_by.length ? `In gebruik door ${n.used_by.join(', ')}` : '';
}
function fillNetDevices(n) {
  const macs = Object.entries(n.status.addresses);
  const byMac = {};
  for (const vm of vms) [vm.network, ...vm.extra_nics].forEach((m, i) => { byMac[vm.mac_addresses?.[i] ?? ''] = vm.name; });
  const items = [];
  if (n.used_by.length) items.push(`Ingesteld bij: ${n.used_by.join(', ')}`);
  for (const [mac, ip] of macs) items.push(`${ip}: ${mac}${byMac[mac] ? ` (${byMac[mac]})` : ''}`);
  if (!items.length) items.push(n.status.running ? 'Nog geen apparaten gezien.' : 'Het netwerk start zodra een VM erop start.');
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
  const n = await call('create_yornet', { kind: $('net-new-kind').value, name: null }, 'Netwerk toegevoegd');
  netSel = n.id;
  $('net-form').dataset.id = '';
  renderNets();
};
$('net-reset').onclick = async () => {
  if (!(await confirmBox('Alle YorNets terugzetten naar de standaard (YorNet1 host-only, YorNet8 NAT)? Eigen netwerken verdwijnen.'))) return;
  try { await call('reset_yornets', {}, 'Standaard hersteld'); } catch { return; }
  netSel = 'yornet8';
  $('net-form').dataset.id = '';
  renderNets();
};
$('ne-delete').onclick = async () => {
  if (!(await confirmBox(`Netwerk "${$('ne-name').value}" verwijderen?`))) return;
  try { await call('delete_yornet', { id: netSel }, 'Netwerk verwijderd'); } catch { return; }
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
    toast('Netwerk opgeslagen');
    $('net-form').dataset.id = '';
    renderNets();
  } catch (err) {
    $('ne-error').textContent = String(err);
  }
};
setInterval(() => { if ($('nets-dialog').open) { loadNets().then(() => { const n = yornets.find((x) => x.id === netSel); if (n) fillNetDevices(n); }); } }, 3000);

// ---------- Systeemcontrole: wat de computer nog nodig heeft ----------
let checks = [];
function renderChecks() {
  const missing = checks.filter((c) => !c.ok);
  const banner = $('setup-banner');
  if (!missing.length || banner.dataset.later) { banner.classList.add('hidden'); return; }
  const fixable = missing.filter((c) => c.auto);
  const reboot = missing.filter((c) => !c.auto && c.needs_reboot);
  $('setup-text').textContent = fixable.length
    ? `Nog in te stellen: ${fixable.map((c) => c.title).join(', ')}. YorVM kan dit automatisch doen.`
    : reboot.length
      ? `${reboot.map((c) => c.title).join(', ')}: herstart je computer om dit te activeren.`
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
    checks = await busy('Instellen… (bevestig het venster van je systeem)', call('host_fix'));
    const reboot = checks.some((c) => !c.ok && c.needs_reboot);
    toast(reboot ? 'Ingesteld. Herstart je computer om alles te activeren.' : 'Alles ingesteld', reboot);
  } catch { /* al getoond */ }
  renderChecks();
};

// ---------- Updates van YorVM ----------
async function checkUpdate() {
  try {
    const u = await invoke('check_update');
    if (!u) return;
    $('update-text').textContent = `YorVM ${u.version} is beschikbaar.`;
    $('update-banner').classList.remove('hidden');
  } catch { /* offline of geen updateserver: stil negeren */ }
}
$('update-later').onclick = () => $('update-banner').classList.add('hidden');
$('update-go').onclick = async () => {
  if (!(await confirmBox('YorVM bijwerken? De update wordt gecontroleerd op de handtekening, geïnstalleerd, en YorVM herstart.'))) return;
  try { await busy('Update downloaden en installeren…', call('install_update')); } catch { /* al getoond */ }
};

init().catch((e) => toast('Opstarten mislukt: ' + e, true));

// ---------- Zelftest ----------
let selftestText = '';
async function runSelftest() {
  const list = $('selftest-list');
  list.innerHTML = '<li class="muted">Bezig met testen…</li>';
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
    $('selftest-saved').textContent = r.saved ? `Rapport bewaard: ${r.saved}` : '';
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
  try { await navigator.clipboard.writeText(selftestText); toast('Gekopieerd'); } catch { toast('Kopiëren lukte niet', true); }
};
