import { invoke } from '@tauri-apps/api/core';

export const api = {
  connect: (uri) => invoke('connect', { uri }),
  disconnect: (connId) => invoke('disconnect', { connId }),
  hostInfo: (connId) => invoke('host_info', { connId }),
  listDomains: (connId) => invoke('list_domains', { connId }),
  action: (connId, uuid, action) => invoke('domain_action', { connId, uuid, action }),
  getXml: (connId, uuid, inactive = true) => invoke('get_xml', { connId, uuid, inactive }),
  defineXml: (connId, xml) => invoke('define_xml', { connId, xml }),
  openConsole: (connId, uuid) => invoke('open_console', { connId, uuid }),
};

export const createApi = {
  options: (connId) => invoke('create_options', { connId }),
  create: (connId, spec) => invoke('create_vm', { connId, spec }),
};

export const devApi = {
  listMedia: (connId, uuid) => invoke('list_media', { connId, uuid }),
  changeMedia: (connId, uuid, target, path) => invoke('change_media', { connId, uuid, target, path }),
};

export const guestApi = {
  info: (connId, uuid) => invoke('guest_info', { connId, uuid }),
};
