// YorVM UI – plain JavaScript (ES-module), geen bundler nodig.
import RFB from './vendor/novnc/core/rfb.js';

const T = window.__TAURI__;
const invoke = T.core.invoke;
const $ = (id) => document.getElementById(id);
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);

let host = null;
let templates = [];
let vms = [];
let selected = null;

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
async function busy(text, promise) {
  $('busy-text').textContent = text;
  $('busy').classList.remove('hidden');
  try { return await promise; } finally { $('busy').classList.add('hidden'); }
}

async function confirmBox(msg) {
  if (T.dialog?.ask) return T.dialog.ask(msg, { title: 'YorVM', kind: 'warning' });
  return window.confirm(msg);
}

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
  await refresh();
  setInterval(refresh, 3000);
}

async function refresh() {
  vms = await invoke('list_vms').catch(() => vms);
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
    vm.paused ? '<span class="badge slow">gepauzeerd</span>'
      : vm.running ? '<span class="badge ok">draait</span>' : '<span class="badge">uit</span>',
  ].join('');

  const r = vm.running;
  $('d-start').classList.toggle('hidden', r);
  $('d-start-iso').classList.toggle('hidden', r || !vm.iso);
  for (const id of ['d-stop', 'd-kill', 'd-reset']) $(id).classList.toggle('hidden', !r);
  $('d-pause').classList.toggle('hidden', !r || vm.paused);
  $('d-resume').classList.toggle('hidden', !r || !vm.paused);
  $('d-delete').disabled = r;
  $('d-window').parentElement.classList.toggle('hidden', r);
  for (const id of ['t-settings', 't-clone', 't-export', 't-check']) $(id).disabled = r;
  $('tools-hint').classList.toggle('hidden', !r);

  const warn = $('accel-warning');
  warn.classList.toggle('hidden', !rt?.accel_fallback);
  if (rt?.accel_fallback) warn.textContent = 'Hardwareversnelling werkt niet; de VM draait via emulatie en is daardoor traag. ' + host.accel_help;

  const fw = vm.secure_boot ? 'UEFI + Secure Boot' : (vm.uefi || vm.arch !== 'x86_64') ? 'UEFI' : 'BIOS';
  const pf = vm.port_forwards.map((p) => `${p.protocol} ${p.host_port}→${p.guest_port}`).join(', ');
  const rows = [
    ['CPU\'s', vm.cpus],
    ['Geheugen', `${vm.memory_mb} MB`],
    ['Schijf', `${vm.disk_gb} GB (${vm.disk_bus})`],
    ['Firmware', fw + (vm.tpm ? ' + TPM' : '')],
    ['Netwerk', vm.network === 'none' ? 'geen' : `NAT (${vm.nic})`],
    ['Poorten', pf || '–'],
    ['Klembord', vm.clipboard ? 'gedeeld' : 'uit'],
    ['ISO', vm.iso ?? '–'],
    ['Notities', vm.notes || '–'],
    ['QEMU-log', `${host.data_dir}/${vm.id}/qemu.log`],
  ];
  $('d-config').innerHTML = rows.map(([k]) => `<dt>${k}</dt><dd></dd>`).join('');
  $('d-config').querySelectorAll('dd').forEach((dd, i) => (dd.textContent = rows[i][1]));

  updateScreen(vm);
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
    if (name.startsWith('auto-')) span.className = 'muted';
    const btns = document.createElement('span');
    btns.className = 'row';
    const apply = Object.assign(document.createElement('button'), { className: 'mini', textContent: 'Terugzetten' });
    apply.onclick = async () => {
      if (!(await confirmBox(`VM terugzetten naar "${name}"?\nDe huidige toestand wordt eerst automatisch bewaard als vangnet.`))) return;
      await busy('Snapshot terugzetten…', call('snapshot', { id, action: 'apply', name }, 'Teruggezet (vangnet-snapshot gemaakt)'));
      loadSnapshots();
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

// ---------- VM-acties ----------
const act = (fn) => async () => { try { await fn(); } catch { /* al getoond */ } finally { refresh(); } };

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
$('d-pause').onclick = act(() => call('pause_vm', { id: selected, pause: true }, 'Gepauzeerd'));
$('d-resume').onclick = act(() => call('pause_vm', { id: selected, pause: false }, 'Hervat'));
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
  await busy('Snapshot maken…', call('snapshot', { id: selected, action: 'create', name }, 'Snapshot gemaakt'));
  $('snap-name').value = '';
  loadSnapshots();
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
async function browseIso(input) {
  if (!T.dialog?.open) { input.focus(); return; }
  const p = await T.dialog.open({ filters: [{ name: 'Schijfimage', extensions: ['iso', 'img'] }] });
  if (p) input.value = p;
}
$('n-browse').onclick = () => browseIso($('n-iso'));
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
    <td><button type="button" class="mini danger">✕</button></td>`;
  tr.querySelector('.pf-proto').value = pf.protocol;
  tr.querySelector('.pf-host').value = pf.host_port;
  tr.querySelector('.pf-guest').value = pf.guest_port;
  tr.querySelector('.pf-lan').checked = pf.expose_to_lan;
  tr.querySelector('button').onclick = () => tr.remove();
  return tr;
}
$('pf-add').onclick = () => $('pf-rows').append(pfRow());

$('t-settings').onclick = async () => {
  editing = await call('get_vm', { id: selected });
  const v = editing;
  $('s-name').value = v.name;
  $('s-iso').value = v.iso ?? '';
  $('s-clipboard').checked = v.clipboard;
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
  $('s-net').value = v.network;
  $('pf-rows').replaceChildren(...v.port_forwards.map(pfRow));
  $('s-extra').value = v.extra_args.join('\n');
  $('s-error').textContent = '';
  document.querySelector('#set-tabs button').click();
  $('set-dialog').showModal();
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
    notes: $('s-notes').value,
    cpus: +$('s-cpus').value,
    memory_mb: +$('s-mem').value,
    disk_gb: +$('s-disk').value,
    disk_bus: $('s-bus').value,
    nic: $('s-nic').value,
    uefi: fw !== 'bios',
    secure_boot: fw === 'uefi-sb',
    tpm: $('s-tpm').checked,
    network: $('s-net').value,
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
    await busy(grows ? 'Schijf vergroten…' : 'Opslaan…', invoke('update_vm', { config }));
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
  try {
    const vm = await busy(linked ? 'Gekoppelde kloon maken…' : 'Volledige kopie maken…',
      invoke('clone_vm', { id: selected, name: $('c-name').value.trim(), linked }));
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
$('btn-import').onclick = async () => {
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
  $('i-warnings').innerHTML = plan.warnings.map((w) => `<li>${esc(w)}</li>`).join('');
  $('i-name').value = plan.name;
  $('i-error').textContent = '';
  $('i-go').disabled = !plan.disks.length;
  $('import-dialog').showModal();
};
$('import-form').onsubmit = async (e) => {
  e.preventDefault();
  try {
    const vm = await busy('Importeren en schijf omzetten… (kan even duren bij grote schijven)',
      invoke('import_vm', { path: importPath, name: $('i-name').value.trim() }));
    $('import-dialog').close();
    selected = vm.id;
    toast(`"${vm.name}" geïmporteerd`);
    refresh();
  } catch (err) {
    $('i-error').textContent = String(err);
  }
};

// ---------- Exporteren ----------
const EXT = { vmdk: 'vmdk', vdi: 'vdi', vhdx: 'vhdx', vhd: 'vhd', qcow2: 'qcow2', raw: 'img' };
$('t-export').onclick = () => { $('e-error').textContent = ''; $('export-dialog').showModal(); };
$('export-form').onsubmit = async (e) => {
  e.preventDefault();
  const format = $('e-format').value;
  if (!T.dialog?.save) { $('e-error').textContent = 'Opslaan-dialoog niet beschikbaar'; return; }
  const dest = await T.dialog.save({ defaultPath: `${selected}.${EXT[format]}`, filters: [{ name: format.toUpperCase(), extensions: [EXT[format]] }] });
  if (!dest) return;
  try {
    await busy('Exporteren…', invoke('export_vm', { id: selected, format, dest }));
    $('export-dialog').close();
    toast(`Geëxporteerd naar ${dest}`);
  } catch (err) {
    $('e-error').textContent = String(err);
  }
};

// ---------- Schijf controleren ----------
$('t-check').onclick = async () => {
  let r;
  try { r = await busy('Schijf controleren…', call('check_disk', { id: selected, repair: false })); } catch { return; }
  if (r.ok) { toast(r.message); return; }
  if (await confirmBox(`${r.message}\n\nNu herstellen? (Maak bij twijfel eerst een export als back-up.)`)) {
    const fixed = await busy('Schijf herstellen…', call('check_disk', { id: selected, repair: true }));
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
  rfb.addEventListener('clipboard', (e) => {
    $('clip-text').value = e.detail.text;
    $('clip-panel').classList.remove('hidden');
  });
}
$('s-clip').onclick = () => $('clip-panel').classList.toggle('hidden');
$('clip-send').onclick = () => {
  if (!rfb) return;
  rfb.clipboardPasteFrom($('clip-text').value);
  toast('Naar het klembord van de VM gestuurd');
};
$('clip-copy').onclick = async () => {
  try { await navigator.clipboard.writeText($('clip-text').value); toast('Gekopieerd'); }
  catch { $('clip-text').select(); document.execCommand('copy'); toast('Gekopieerd'); }
};

init().catch((e) => toast('Opstarten mislukt: ' + e, true));
