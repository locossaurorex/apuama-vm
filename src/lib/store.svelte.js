import { api } from './api.js';
import { t } from './i18n.svelte.js';
import { ask } from './dialog.svelte.js';

const HISTORY = 60;
const SAVED_KEY = 'apuama.connections';

export const app = $state({
  hosts: [],          // HostInfo[]
  saved: [],          // saved URIs; the ones missing from `hosts` are offline
  connecting: {},     // uri -> true while a connection attempt is running
  domains: {},        // connId -> DomainInfo[]
  history: {},        // `${connId}|${uuid}` -> { cpu: number[], mem: number[] }
  selected: null,     // { connId, uuid } | null
  tab: 'overview',
  toasts: [],
  busy: {},           // uuid -> action in flight
  wizard: null,       // connId while the new-VM wizard is open
  hostView: null,     // { connId, page: 'storage' | 'networks' }
});

export function toast(msg, kind = 'error') {
  const id = Math.random();
  app.toasts.push({ id, msg: String(msg), kind });
  setTimeout(() => { app.toasts = app.toasts.filter((t) => t.id !== id); }, 6000);
}

function savedUris() {
  try { return JSON.parse(localStorage.getItem(SAVED_KEY)) ?? ['qemu:///system']; }
  catch { return ['qemu:///system']; }
}
// Edit the saved list one entry at a time: rebuilding it from the connected hosts
// would forget every saved host that happened to be unreachable at startup.
function saveUris(uris) {
  app.saved = [...new Set(uris)];
  localStorage.setItem(SAVED_KEY, JSON.stringify(app.saved));
}

/** Hosts in the order they were saved; ones not in the list go last. */
export function inSavedOrder(hosts, uris) {
  const pos = (h) => { const i = uris.indexOf(h.id); return i < 0 ? uris.length : i; };
  return [...hosts].sort((a, b) => pos(a) - pos(b));
}

// errors that mean "SSH wants a password/passphrase", not "host down" or "unknown host key"
const SSH_AUTH_RE = /Permission denied|authentication failed|wrong passphrase|No user interaction callback|failed to retrieve user response|Authentication callback not provided/i;
const HOST_KEY_RE = /Host key verification failed|host key .* was not accepted/i;

export const offlineUris = () => app.saved.filter((u) => !app.hosts.some((h) => h.id === u));

export async function addConnection(uri, save = true) {
  app.connecting[uri] = true;
  try { return await tryConnect(uri, save); }
  finally { delete app.connecting[uri]; }
}

async function tryConnect(uri, save) {
  let password = null;
  for (;;) {
    try {
      const h = await api.connect(uri, password);
      if (save) saveUris([...savedUris(), h.id]);
      // saved hosts connect in parallel at startup: without this the list follows whoever answers first
      if (!app.hosts.find((x) => x.id === h.id)) app.hosts = inSavedOrder([...app.hosts, h], savedUris());
      await refresh(h.id);
      return true;
    } catch (e) {
      if (/ssh:\/\//.test(uri) && SSH_AUTH_RE.test(String(e)) && !HOST_KEY_RE.test(String(e))) {
        const r = await ask({
          title: t('conn.pwTitle'), message: t(password === null ? 'conn.pwMsg' : 'conn.pwWrong', { uri }),
          input: { label: t('conn.pwLabel'), type: 'password' }, confirmLabel: t('conn.connect'),
        });
        if (r?.value) { password = r.value; continue; }
        return false;
      }
      toast(t('conn.failed', { uri, err: friendlyError(String(e)) }));
      return false;
    }
  }
}

export async function removeConnection(id) {
  await api.disconnect(id).catch(() => {});
  app.hosts = app.hosts.filter((h) => h.id !== id);
  delete app.domains[id];
  if (app.selected?.connId === id) app.selected = null;
  saveUris(savedUris().filter((u) => u !== id));
}

export async function refresh(connId) {
  const list = await api.listDomains(connId);
  app.domains[connId] = list;
  for (const d of list) {
    const key = `${connId}|${d.uuid}`;
    if (!app.history[key]) app.history[key] = { cpu: [], mem: [], disk: [], net: [] };
    const h = app.history[key];
    const memPct = d.state === 'running'
      ? ((d.used_mem_kib ?? d.mem_kib) / d.max_mem_kib) * 100 : 0;
    const [rd, wr, rx, tx] = d.io_bps ?? [0, 0, 0, 0];
    h.cpu.push(d.cpu_pct); h.mem.push(memPct); h.disk.push(rd + wr); h.net.push(rx + tx);
    if (h.cpu.length > HISTORY) { h.cpu.shift(); h.mem.shift(); h.disk.shift(); h.net.shift(); }
  }
}

const reconnecting = new Set();
// shortcut: background reconnect sends no password; a password connection that drops (libvirtd restart) needs re-adding
async function reconnect(connId) {
  if (reconnecting.has(connId)) return;
  reconnecting.add(connId);
  try {
    const h = await api.connect(connId);
    const i = app.hosts.findIndex((x) => x.id === connId);
    if (i >= 0) app.hosts[i] = h;
  } catch {
    // host still down; next tick retries
  } finally {
    reconnecting.delete(connId);
  }
}

export async function refreshHost(connId) {
  try {
    const h = await api.hostInfo(connId);
    const i = app.hosts.findIndex((x) => x.id === connId);
    if (i >= 0) app.hosts[i] = h;
  } catch {}
}

export async function act(connId, uuid, action) {
  app.busy[uuid] = action;
  try {
    await api.action(connId, uuid, action);
    await refresh(connId);
  } catch (e) {
    toast(friendlyError(String(e)));
  } finally {
    delete app.busy[uuid];
  }
}

/** Turn common libvirt errors into actionable messages; keep the original below. */
export function friendlyError(msg) {
  const rules = [
    [/Did not find USB device ([0-9a-f]{4}:[0-9a-f]{4})/i, 'err.usb'],
    [/Cannot access storage file '([^']+)'/i, 'err.storage'],
    [/Network '([^']+)' is not active/i, 'err.network'],
    [/unable to find any master var store for loader: (\S+)/i, 'err.firmware'],
    [/cannot execute binary (\S+): (Permission denied|Permissão negada)/i, 'err.apparmor'],
    [/domain is not running|^the VM is not running/i, 'err.notRunning'],
    [HOST_KEY_RE, 'err.hostKey'],
    [/no polkit agent available|org\.libvirt\.unix\.manage/i, 'err.polkit'],
    // Apuama's own backend errors are English; translate the common ones
    [/^invalid name/i, 'err.badName'],
    [/^a VM named "([^"]+)" already exists$/i, 'err.exists'],
    [/^a shared folder tagged "([^"]+)" already exists$/i, 'err.shareExists'],
    [/^invalid tag/i, 'err.badTag'],
    [/^invalid MAC address: (.*)$/i, 'err.badMac'],
    [/^invalid key combination/i, 'err.badKeys'],
    [/^invalid values$/i, 'err.badResources'],
    [/^prefix must be between/i, 'err.prefix'],
    [/^the (?:folder )?path must be absolute/i, 'err.absPath'],
    [/^provide a disk size or an existing disk/i, 'err.needDisk'],
    [/^shrinking a disk/i, 'err.shrink'],
    [/^shut the VM down/i, 'err.shutDown'],
    [/^shut the VM down first to change the (USB controller|boot)/i, 'err.shutDown'],
    [/^the live memory cannot exceed/i, 'err.balloonMax'],
    [/^start the VM first to change its live memory/i, 'err.balloonOff'],
    [/^TRIM needs a virtio/i, 'err.trimIde'],
    [/^invalid NFS server name/i, 'err.nfsHost'],
    [/^invalid volume group name/i, 'err.vgName'],
    [/^invalid ZFS pool name/i, 'err.zpool'],
    [/^invalid iSCSI (server|target) name/i, 'err.iscsi'],
    [/^volumes of an iSCSI pool are its LUNs/i, 'err.iscsiVols'],
    [/^invalid host bridge name/i, 'err.hostBridge'],
    [/^invalid (memory hot-plug limits|DIMM size)/i, 'err.hotplug'],
    [/^remove the DIMMs first/i, 'err.dimmsFirst'],
    [/^the guest is using the memory of this DIMM/i, 'err.dimmNeeded'],
    [/^the guest did not release the DIMM|unplug of device was rejected by the guest/i, 'err.dimmBusy'],
    [/memory hotplug is not enabled/i, 'err.hotplugOff'],
    [/^invalid NUMA node count/i, 'err.numa'],
    [/^invalid Hyper-V flags/i, 'err.hyperv'],
    [/^the SPICE agent channel needs/i, 'err.spiceAgent'],
    [/^the address must point to a file/i, 'err.bootUrl'],
    [/^invalid kernel (boot files|command line)/i, 'err.kernelBoot'],
    [/^the address must start with https|^invalid download address|^the address must point to/i, 'err.dlUrl'],
    [/^invalid SHA-256/i, 'err.dlSum'],
    [/^invalid CPU set/i, 'err.cpuset'],
    [/^invalid machine identity/i, 'err.smbios'],
    [/^the online vCPUs must be/i, 'err.vcpuOnline'],
    [/^invalid network disk/i, 'err.netDisk'],
    [/^(invalid IPv6|IPv6 prefix)/i, 'err.ipv6'],
    [/io='native' needs either no disk cache or directsync/i, 'err.ioNative'],
    [/^the file is empty/i, 'err.emptyFile'],
    [/^a volume named "([^"]+)" already exists in this pool/i, 'err.volExists'],
    [/^the NFS export must be/i, 'err.nfsExport'],
    [/^the VM has no writable disk to snapshot/i, 'err.noSnapDisk'],
    [/^this VM has no VNC or SPICE/i, 'err.noDisplay'],
    [/^this VM has no serial port/i, 'err.noSerial'],
    [/does not listen on a TCP port/i, 'err.noTcpRemote'],
    [/^volume in use by: (.+)$/i, 'err.volInUse'],
    [/^checksum mismatch for (\S+):/i, 'err.checksum'],
    [/^download interrupted \((\d+) of (\d+) bytes\)/i, 'err.downloadCut'],
    [/^download failed: (.*)$/i, 'err.download'],
    [/^this USB device is already redirected/i, 'err.usbBusy'],
    [/^(?:libusb_init|usbredirhost_open) failed/i, 'err.usbHost'],
    [/^SPICE: permission denied/i, 'err.spiceAuth'],
    [/^SPICE: /, 'err.spice'],
    // live migration (migrate.rs)
    [/^choose a different host/i, 'err.sameHost'],
    [/^the destination already has a VM "([^"]+)"/i, 'err.destExists'],
    [/^storage pool "([^"]+)" is not active on the destination/i, 'err.destPool'],
    [/^pool "([^"]+)" on the destination already has a volume "([^"]+)"/i, 'err.destVol'],
    [/insufficient free space|cannot create '[^']+': out of space/i, 'err.vgFull'],
    [/does not support volume creation from an existing volume/i, 'err.noVolClone'],
    [/Cannot grow device files|does not support changing of volume capacity/i, 'err.blockGrow'],
    [/^disk (\S+) is on the network, so it can't be copied/i, 'err.diskNet'],
    [/^disk (\S+) is not a file, so it can't be moved/i, 'err.diskNotFile'],
    [/open logical volume/i, 'err.vgBusy'],
    [/storage volume '([^']+)' exists already/i, 'err.volExists'],
    [/^not enough space in pool "([^"]+)": needs (\d+) GiB, has (\d+) GiB/i, 'err.noSpace'],
    [/^disk (\S+) has snapshots/i, 'err.diskSnapshots'],
  ];
  for (const [re, key] of rules) {
    const m = msg.match(re);
    if (m) {
      const nice = t(key, { v: m[1] ?? '', w: m[2] ?? '', x: m[3] ?? '' });
      return nice === msg ? msg : `${nice}\n\n${msg}`;
    }
  }
  return msg;
}

export function selectedDomain() {
  const s = app.selected;
  if (!s) return null;
  return app.domains[s.connId]?.find((d) => d.uuid === s.uuid) ?? null;
}

export async function start() {
  setInterval(() => app.hosts.forEach((h) => refresh(h.id).catch(() => reconnect(h.id))), 2000);
  setInterval(() => app.hosts.forEach((h) => refreshHost(h.id)), 10000);
  // last: a host that is down takes long to fail and must not hold back the refresh of the others
  app.saved = savedUris();
  await Promise.all(app.saved.map((u) => addConnection(u, false)));
}

export const fmtRate = (bps) => {
  const u = ['B/s', 'KB/s', 'MB/s', 'GB/s'];
  let i = 0;
  while (bps >= 1024 && i < u.length - 1) { bps /= 1024; i++; }
  return `${bps.toFixed(i && bps < 10 ? 1 : 0)} ${u[i]}`;
};

export const fmtMem = (kib) => {
  const g = kib / 1024 / 1024;
  return g >= 1 ? `${g.toFixed(g >= 10 ? 0 : 1)} GiB` : `${Math.round(kib / 1024)} MiB`;
};

export const stateLabel = (s) => t(`state.${s}`);
