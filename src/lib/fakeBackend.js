// Test data in the exact shape the Rust commands return (ui.test.js checks the fields against
// the Rust structs), one VM running and one shut off so both variants of each screen render.
export const CONN = 'qemu:///system', ON = 'uuid-on', OFF = 'uuid-off';
const GIB = 1024 ** 3;

const domain = { uuid: ON, name: 'web', state: 'running', vcpus: 2, max_mem_kib: 4194304, mem_kib: 4194304, used_mem_kib: 1048576, cpu_pct: 12.5, io_bps: [1, 2, 3, 4], autostart: false, persistent: true, saved: false };
const nic = { mac: '52:54:00:00:00:01', kind: 'network', source: 'default', model: 'virtio', link_up: true, boot_order: null };
const disk = { target: 'vda', bus: 'virtio', device: 'disk', source: '/images/web.qcow2', format: 'qcow2', discard: false, cache: '', io: '', boot_order: 1, capacity_bytes: 20 * GIB, allocation_bytes: 5 * GIB };

export const shapes = {
  HostInfo: { id: CONN, uri: CONN, hostname: 'testhost', hypervisor: 'QEMU', hyp_version: '8.2.2', lib_version: '10.0.0', cpu_model: 'x86_64', cpus: 8, mhz: 3000, memory_kib: 33554432, free_memory_kib: 16777216, used_memory_kib: 16777216 },
  DomainInfo: domain,
  Hardware: {
    vcpus: 2, memory_mib: 4096, balloon_mib: 4096, firmware: 'efi', machine: 'q35', cpu_mode: 'host-passthrough', cpu_threads: 1, numa_nodes: 1, max_memory_mib: 8192, mem_slots: 4, dimms: [512, 1024], boot_menu: false,
    disks: [disk, { ...disk, target: 'vdb', source: 'iscsi://10.0.0.1:3260/iqn.test:disk/0', format: 'raw', boot_order: null }, { ...disk, target: 'sda', bus: 'sata', device: 'cdrom', source: null, boot_order: null }],
    nics: [nic], host_cpus: 8, host_memory_mib: 32768, pending_restart: false, shares: [{ source: '/srv/share', tag: 'share' }], video: 'virtio', tpm: true, usb: 'qemu-xhci', vcpu_pins: ['', ''], direct_kernel: null,
    smbios: { manufacturer: '', product: '', version: '', serial: '' }, on_crash: 'destroy', hyperv: [], clock: 'utc', vcpu_current: 2, cpuset: '', extras: ['guest-agent'], sound: '',
  },
  Disk: disk,
  Nic: nic,
  CreateOptions: { pools: [{ name: 'default', active: true, available_bytes: 100 * GIB }], networks: [{ name: 'default', active: true }], emulator: '/usr/bin/qemu-system-x86_64', efi: true, tpm: true, host_cpus: 8, host_memory_mib: 32768, local: true },
  Pool: { name: 'default', kind: 'dir', path: '/images', active: true, autostart: true, persistent: true, capacity: 100 * GIB, allocation: 40 * GIB, available: 60 * GIB, volumes: 1 },
  Volume: { name: 'web.qcow2', path: '/images/web.qcow2', format: 'qcow2', capacity: 20 * GIB, allocation: 5 * GIB, used_by: ['web'] },
  Net: { name: 'default', active: true, autostart: true, persistent: true, bridge: 'virbr0', mode: 'nat', ip: '192.168.122.1', prefix: 24, dhcp_start: '192.168.122.2', dhcp_end: '192.168.122.254', hosts: [{ mac: nic.mac, ip: '192.168.122.10', name: 'web' }], leases: [{ mac: nic.mac, ip: '192.168.122.10', prefix: 24, hostname: 'web', expires: 1800000000 }] },
  Snapshot: { name: 'before-upgrade', description: 'clean', created: 1790000000, state: 'shutoff', parent: null, current: true, with_memory: false },
  GuestInfo: { agent: true, hostname: 'web', os: 'Alpine Linux', kernel: '7.3.9', ips: [{ iface: 'eth0', addr: '192.168.122.10', prefix: 24, v6: false }], ip_source: 'agent', filesystems: [{ mount: '/', used_bytes: GIB, total_bytes: 10 * GIB }] },
  Media: { target: 'sda', bus: 'sata', device: 'cdrom', source: null },
  HostDevices: { usb: [{ vendor_id: '0x1234', product_id: '0x5678', vendor: 'Acme', product: 'Stick', bus: 1, device: 2 }], pci: [{ address: '0000:03:00.0', vendor: 'Acme', product: 'Card', class: '0x030000', kind: 'display', driver: 'vfio-pci', iommu_group: 5, risk: null }] },
  Attached: { kind: 'usb', id: '0x1234:0x5678', optional: true, live: true },
};

const replies = {
  connect: shapes.HostInfo, host_info: shapes.HostInfo,
  list_domains: [domain, { ...domain, uuid: OFF, name: 'old', state: 'shutoff', used_mem_kib: null }],
  get_hardware: shapes.Hardware, create_options: shapes.CreateOptions, list_pools: [shapes.Pool, { ...shapes.Pool, name: 'san', kind: 'iscsi' }],
  list_volumes: [shapes.Volume], list_networks: [shapes.Net], list_snapshots: [shapes.Snapshot], guest_info: shapes.GuestInfo,
  list_media: [shapes.Media], list_host_devices: shapes.HostDevices, list_passthrough: [shapes.Attached], get_description: 'notes', get_xml: '<domain/>',
  iso_catalog: [{ id: 'alpine', label: 'Alpine Linux' }], usb_channels: 0, usb_redirections: [], usb_list_local: [],
  'plugin:app|version': '0.0.0',
};
// answered, but with nothing to show
const actions = ['remove_dimm', 'domain_action', 'pool_action', 'delete_volume'];
const refused = { open_console: 'the VM is not running', open_serial: 'the VM is not running' };

/** An IPC handler; `calls` collects [command, args] and `unknown` the commands with no fixture. */
export function fakeBackend(calls, unknown, fail = {}) {
  return (cmd, args) => {
    calls.push([cmd, args]);
    const error = fail[cmd] ?? refused[cmd];
    if (error) throw error;
    if (cmd in replies) return structuredClone(replies[cmd]);
    if (!actions.includes(cmd)) unknown.push(cmd);
    return null;
  };
}
