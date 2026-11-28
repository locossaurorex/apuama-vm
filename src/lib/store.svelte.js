import { api } from './api.js';

const HISTORY = 60;
const SAVED_KEY = 'apuama.connections';

export const app = $state({
  hosts: [],          // HostInfo[]
  domains: {},        // connId -> DomainInfo[]
  history: {},        // `${connId}|${uuid}` -> { cpu: number[], mem: number[] }
  selected: null,     // { connId, uuid } | null
  tab: 'overview',
  toasts: [],
  busy: {},           // uuid -> action in flight
  wizard: null,       // connId while the new-VM wizard is open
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
function persist() {
  localStorage.setItem(SAVED_KEY, JSON.stringify(app.hosts.map((h) => h.id)));
}

export async function addConnection(uri, save = true) {
  try {
    const h = await api.connect(uri);
    if (!app.hosts.find((x) => x.id === h.id)) app.hosts.push(h);
    if (save) persist();
    await refresh(h.id);
    return true;
  } catch (e) {
    toast(`Falha ao conectar em ${uri}: ${e}`);
    return false;
  }
}

export async function removeConnection(id) {
  await api.disconnect(id).catch(() => {});
  app.hosts = app.hosts.filter((h) => h.id !== id);
  delete app.domains[id];
  if (app.selected?.connId === id) app.selected = null;
  persist();
}

export async function refresh(connId) {
  const list = await api.listDomains(connId);
  app.domains[connId] = list;
  for (const d of list) {
    const key = `${connId}|${d.uuid}`;
    if (!app.history[key]) app.history[key] = { cpu: [], mem: [] };
    const h = app.history[key];
    const memPct = d.state === 'running'
      ? ((d.used_mem_kib ?? d.mem_kib) / d.max_mem_kib) * 100 : 0;
    h.cpu.push(d.cpu_pct); h.mem.push(memPct);
    if (h.cpu.length > HISTORY) { h.cpu.shift(); h.mem.shift(); }
  }
}

const reconnecting = new Set();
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
    [/Did not find USB device ([0-9a-f]{4}:[0-9a-f]{4})/i,
      (m) => `O dispositivo USB ${m[1]} configurado nesta VM não está conectado ao host. Conecte-o, ou remova o <hostdev> na aba XML.`],
    [/Cannot access storage file '([^']+)'/i,
      (m) => `Arquivo de disco não encontrado ou sem permissão: ${m[1]}`],
    [/Network '([^']+)' is not active/i,
      (m) => `A rede virtual "${m[1]}" está parada. Inicie-a com: virsh net-start ${m[1]}`],
    [/unable to find any master var store for loader: (\S+)/i,
      (m) => `O firmware UEFI da VM não foi encontrado (${m[1]}). O arquivo foi movido ou apagado? Corrija os caminhos de <loader>/<nvram> na aba XML.`],
    [/cannot execute binary (\S+): (Permission denied|Permissão negada)/i,
      (m) => `A libvirt tentou executar ${m[1]} e foi bloqueada (AppArmor). Ela deve usar o QEMU do sistema em /usr/bin; veja o PATH do serviço libvirtd.`],
    [/domain is not running/i, () => 'A VM não está em execução.'],
  ];
  for (const [re, fmt] of rules) {
    const m = msg.match(re);
    if (m) return `${fmt(m)}\n\n${msg}`;
  }
  return msg;
}

export function selectedDomain() {
  const s = app.selected;
  if (!s) return null;
  return app.domains[s.connId]?.find((d) => d.uuid === s.uuid) ?? null;
}

export async function start() {
  await Promise.all(savedUris().map((u) => addConnection(u, false)));
  persist();
  setInterval(() => app.hosts.forEach((h) => refresh(h.id).catch(() => reconnect(h.id))), 2000);
  setInterval(() => app.hosts.forEach((h) => refreshHost(h.id)), 10000);
}

export const fmtMem = (kib) => {
  const g = kib / 1024 / 1024;
  return g >= 1 ? `${g.toFixed(g >= 10 ? 0 : 1)} GiB` : `${Math.round(kib / 1024)} MiB`;
};

export const STATE_LABEL = {
  running: 'Em execução', paused: 'Pausada', shutoff: 'Desligada',
  'shutting-down': 'Desligando', crashed: 'Travou', suspended: 'Suspensa', unknown: 'Desconhecido',
};
