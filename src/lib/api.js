import { invoke } from '@tauri-apps/api/core';

export const api = {
  screenshot: (connId, uuid, path) => invoke('screenshot_vm', { connId, uuid, path }),
  sendKeys: (connId, uuid, keys) => invoke('send_keys', { connId, uuid, keys }),
  getDescription: (connId, uuid) => invoke('get_description', { connId, uuid }),
  setDescription: (connId, uuid, text) => invoke('set_description', { connId, uuid, text }),
  renameVm: (connId, uuid, name) => invoke('rename_vm', { connId, uuid, name }),
  deleteVm: (connId, uuid, deleteDisks) => invoke('delete_vm', { connId, uuid, deleteDisks }),
  connect: (uri, password = null) => invoke('connect', { uri, password }),
  disconnect: (connId) => invoke('disconnect', { connId }),
  hostInfo: (connId) => invoke('host_info', { connId }),
  listDomains: (connId) => invoke('list_domains', { connId }),
  action: (connId, uuid, action) => invoke('domain_action', { connId, uuid, action }),
  getXml: (connId, uuid, inactive = true) => invoke('get_xml', { connId, uuid, inactive }),
  defineXml: (connId, xml) => invoke('define_xml', { connId, xml }),
  openConsole: (connId, uuid) => invoke('open_console', { connId, uuid }),
  cloneVm: (connId, uuid, name) => invoke('clone_vm', { connId, uuid, name }),
  migrateVm: (connId, uuid, spec) => invoke('migrate_vm', { connId, uuid, spec }),
};

export const createApi = {
  options: (connId) => invoke('create_options', { connId }),
  create: (connId, spec) => invoke('create_vm', { connId, spec }),
  isoCatalog: () => invoke('iso_catalog'),
  downloadBootFile: (connId, pool, role, url) => invoke('download_boot_file', { connId, pool, role, url }),
  downloadIsoUrl: (connId, pool, url, sha256) => invoke('download_iso_url', { connId, pool, url, sha256 }),
  downloadIso: (connId, pool, id) => invoke('download_iso', { connId, pool, id }),
};

export const devApi = {
  listMedia: (connId, uuid) => invoke('list_media', { connId, uuid }),
  changeMedia: (connId, uuid, target, path) => invoke('change_media', { connId, uuid, target, path }),
};

export const guestApi = {
  info: (connId, uuid) => invoke('guest_info', { connId, uuid }),
};

export const hwApi = {
  get: (connId, uuid) => invoke('get_hardware', { connId, uuid }),
  setResources: (connId, uuid, res) => invoke('set_resources', { connId, uuid, res }),
  setDiskDiscard: (connId, uuid, target, on) => invoke('set_disk_discard', { connId, uuid, target, on }),
  setNic: (connId, uuid, mac, network, model) => invoke('set_nic', { connId, uuid, mac, network, model }),
  setDiskCache: (connId, uuid, target, mode) => invoke('set_disk_cache', { connId, uuid, target, mode }),
  setExtra: (connId, uuid, kind, on) => invoke('set_extra', { connId, uuid, kind, on }),
  setDiskIo: (connId, uuid, target, mode) => invoke('set_disk_io', { connId, uuid, target, mode }),
  setFirmware: (connId, uuid, efi) => invoke('set_firmware', { connId, uuid, efi }),
  setBalloon: (connId, uuid, mib) => invoke('set_balloon', { connId, uuid, mib }),
  setUsbController: (connId, uuid, model) => invoke('set_usb_controller', { connId, uuid, model }),
  setCpuset: (connId, uuid, set) => invoke('set_cpuset', { connId, uuid, set }),
  setVcpuCurrent: (connId, uuid, n) => invoke('set_vcpu_current', { connId, uuid, n }),
  setClock: (connId, uuid, offset) => invoke('set_clock', { connId, uuid, offset }),
  setHyperv: (connId, uuid, flags) => invoke('set_hyperv', { connId, uuid, flags }),
  setOnCrash: (connId, uuid, action) => invoke('set_on_crash', { connId, uuid, action }),
  setSmbios: (connId, uuid, smbios) => invoke('set_smbios', { connId, uuid, smbios }),
  clearDirectKernel: (connId, uuid) => invoke('clear_direct_kernel', { connId, uuid }),
  setVcpuPins: (connId, uuid, pins) => invoke('set_vcpu_pins', { connId, uuid, pins }),
  setNuma: (connId, uuid, nodes) => invoke('set_numa', { connId, uuid, nodes }),
  setMaxMemory: (connId, uuid, slots, maxMib) => invoke('set_max_memory', { connId, uuid, slots, maxMib }),
  addDimm: (connId, uuid, sizeMib) => invoke('add_dimm', { connId, uuid, sizeMib }),
  removeDimm: (connId, uuid, sizeMib) => invoke('remove_dimm', { connId, uuid, sizeMib }),
  setSound: (connId, uuid, model) => invoke('set_sound', { connId, uuid, model }),
  setTpm: (connId, uuid, enabled) => invoke('set_tpm', { connId, uuid, enabled }),
  setVideo: (connId, uuid, model) => invoke('set_video', { connId, uuid, model }),
  setBootOrder: (connId, uuid, order, menu) => invoke('set_boot_order', { connId, uuid, order, menu }),
  addNetworkDisk: (connId, uuid, disk) => invoke('add_network_disk', { connId, uuid, disk }),
  addDisk: (connId, uuid, disk) => invoke('add_disk', { connId, uuid, disk }),
  removeDisk: (connId, uuid, target, deleteFile) => invoke('remove_disk', { connId, uuid, target, deleteFile }),
  resizeDisk: (connId, uuid, target, sizeGib) => invoke('resize_disk', { connId, uuid, target, sizeGib }),
  addNic: (connId, uuid, nic) => invoke('add_nic', { connId, uuid, nic }),
  removeNic: (connId, uuid, mac) => invoke('remove_nic', { connId, uuid, mac }),
  setNicLink: (connId, uuid, mac, up) => invoke('set_nic_link', { connId, uuid, mac, up }),
  addShare: (connId, uuid, share) => invoke('add_share', { connId, uuid, share }),
  removeShare: (connId, uuid, tag) => invoke('remove_share', { connId, uuid, tag }),
};

export const snapApi = {
  list: (connId, uuid) => invoke('list_snapshots', { connId, uuid }),
  create: (connId, uuid, snap) => invoke('create_snapshot', { connId, uuid, snap }),
  revert: (connId, uuid, name) => invoke('revert_snapshot', { connId, uuid, name }),
  remove: (connId, uuid, name) => invoke('delete_snapshot', { connId, uuid, name }),
};

export const ptApi = {
  hostDevices: (connId) => invoke('list_host_devices', { connId }),
  list: (connId, uuid) => invoke('list_passthrough', { connId, uuid }),
  attach: (connId, uuid, kind, id) => invoke('attach_hostdev', { connId, uuid, kind, id }),
  detach: (connId, uuid, kind, id) => invoke('detach_hostdev', { connId, uuid, kind, id }),
};

export const storageApi = {
  pools: (connId) => invoke('list_pools', { connId }),
  poolAction: (connId, name, action) => invoke('pool_action', { connId, name, action }),
  createPool: (connId, pool) => invoke('create_pool', { connId, pool }),
  volumes: (connId, pool) => invoke('list_volumes', { connId, pool }),
  createVolume: (connId, pool, vol) => invoke('create_volume', { connId, pool, vol }),
  uploadVolume: (connId, pool, path) => invoke('upload_volume', { connId, pool, path }),
  downloadVolume: (connId, pool, name, dest) => invoke('download_volume', { connId, pool, name, dest }),
  deleteVolume: (connId, pool, name) => invoke('delete_volume', { connId, pool, name }),
  cloneVolume: (connId, pool, name, newName) => invoke('clone_volume', { connId, pool, name, newName }),
};

export const netApi = {
  list: (connId) => invoke('list_networks', { connId }),
  action: (connId, name, action) => invoke('network_action', { connId, name, action }),
  create: (connId, net) => invoke('create_network', { connId, net }),
  setRange: (connId, name, start, end) => invoke('set_dhcp_range', { connId, name, start, end }),
  addHost: (connId, name, host) => invoke('add_dhcp_host', { connId, name, host }),
  removeHost: (connId, name, mac) => invoke('remove_dhcp_host', { connId, name, mac }),
};

export const serialApi = {
  open: (connId, uuid) => invoke('open_serial', { connId, uuid }),
  add: (connId, uuid) => invoke('add_serial', { connId, uuid }),
};

export const clipboardApi = {
  readText: () => invoke('clipboard_read'),
  writeText: (text) => invoke('clipboard_write', { text }),
};

export const usbApi = {
  listLocal: () => invoke('usb_list_local'),
  redirect: (connId, uuid, session, bus, addr) => invoke('usb_redirect', { connId, uuid, session, bus, addr }),
  stop: (id) => invoke('usb_stop', { id }),
  active: (uuid) => invoke('usb_redirections', { uuid }),
  channels: (connId, uuid) => invoke('usb_channels', { connId, uuid }),
  addChannels: (connId, uuid) => invoke('usb_add_channels', { connId, uuid }),
};
