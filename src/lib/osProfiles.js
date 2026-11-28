// OS presets for the new-VM wizard. `match` runs against the ISO/disk file name.
// osinfo ids follow libosinfo so other tools (virt-manager, GNOME Boxes) recognise them.
export const OS_PROFILES = [
  { id: 'ubuntu', label: 'Ubuntu', family: 'linux', color: '#E95420', mem: 4096, cpus: 2, disk: 30, efi: true,
    match: /ubuntu-(\d+\.\d+)/i, osinfo: (m) => `http://ubuntu.com/ubuntu/${m?.[1] ?? '24.04'}` },
  { id: 'debian', label: 'Debian', family: 'linux', color: '#A80030', mem: 2048, cpus: 2, disk: 20, efi: true,
    match: /debian-(\d+)/i, osinfo: (m) => `http://debian.org/debian/${m?.[1] ?? '12'}` },
  { id: 'fedora', label: 'Fedora', family: 'linux', color: '#51A2DA', mem: 4096, cpus: 2, disk: 30, efi: true,
    match: /fedora.*?-(\d{2})/i, osinfo: (m) => `http://fedoraproject.org/fedora/${m?.[1] ?? '41'}` },
  { id: 'linux', label: 'Other Linux', labelKey: 'os.linux', family: 'linux', color: '#F5C211', mem: 2048, cpus: 2, disk: 20, efi: true,
    match: /arch|mint|manjaro|opensuse|alpine|rocky|alma|centos|pop-os|kali/i, osinfo: () => 'http://libosinfo.org/linux/2022' },
  { id: 'win11', label: 'Windows 11', family: 'windows', color: '#0078D4', mem: 8192, cpus: 4, disk: 80, efi: true, tpm: true,
    match: /win(dows)?[ _-]?11/i, osinfo: () => 'http://microsoft.com/win/11' },
  { id: 'win10', label: 'Windows 10', family: 'windows', color: '#00A4EF', mem: 4096, cpus: 2, disk: 64, efi: true,
    match: /win(dows)?[ _-]?10/i, osinfo: () => 'http://microsoft.com/win/10' },
  { id: 'win7', label: 'Windows 7', family: 'windows-legacy', color: '#3E8EDE', mem: 2048, cpus: 2, disk: 40, efi: false,
    match: /win(dows)?[ _-]?7|GRTMPVOL/i, osinfo: () => 'http://microsoft.com/win/7' },
  { id: 'other', label: 'Other', labelKey: 'os.other', family: 'other', color: '#8A90A2', mem: 2048, cpus: 2, disk: 20, efi: false,
    match: null, osinfo: () => null },
];

export function detectOs(path) {
  const name = path.split(/[\\/]/).pop() ?? '';
  for (const p of OS_PROFILES) {
    const m = p.match && name.match(p.match);
    if (m) return { profile: p, m };
  }
  return null;
}

export function suggestName(profile, m, taken) {
  let base = profile.id === 'other' ? 'vm' : profile.id;
  if (m?.[1]) base += `-${m[1]}`;
  let name = base, i = 2;
  while (taken.has(name)) name = `${base}-${i++}`;
  return name;
}
