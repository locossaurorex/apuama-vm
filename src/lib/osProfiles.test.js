import { describe, it, expect } from 'vitest';
import { detectOs, suggestName, OS_PROFILES } from './osProfiles.js';

describe('detectOs', () => {
  it('reads the version from the file name', () => {
    const r = detectOs('/isos/ubuntu-24.04.2-desktop-amd64.iso');
    expect(r.profile.id).toBe('ubuntu');
    expect(r.profile.osinfo(r.m)).toBe('http://ubuntu.com/ubuntu/24.04');
  });
  it('tells Windows 11 from Windows 10 and picks legacy for Windows 7', () => {
    expect(detectOs('Win11_23H2.iso').profile.id).toBe('win11');
    expect(detectOs('C:\\isos\\windows-10.iso').profile.id).toBe('win10');
    expect(detectOs('GRTMPVOL_EN.iso').profile.id).toBe('win7');
  });
  it('groups other Linux distributions and gives up on unknown names', () => {
    expect(detectOs('archlinux-2025.iso').profile.id).toBe('linux');
    expect(detectOs('mystery.iso')).toBeNull();
  });
  it('every profile has the fields the wizard relies on', () => {
    for (const p of OS_PROFILES) {
      expect(p.mem).toBeGreaterThanOrEqual(512);
      expect(p.cpus).toBeGreaterThan(0);
      expect(p.disk).toBeGreaterThan(0);
      expect(typeof p.osinfo).toBe('function');
    }
  });
});

describe('suggestName', () => {
  const ubuntu = OS_PROFILES.find((p) => p.id === 'ubuntu');
  it('uses the version and avoids names already taken', () => {
    expect(suggestName(ubuntu, ['', '24.04'], new Set())).toBe('ubuntu-24.04');
    expect(suggestName(ubuntu, ['', '24.04'], new Set(['ubuntu-24.04', 'ubuntu-24.04-2']))).toBe('ubuntu-24.04-3');
  });
  it('calls an unknown system "vm"', () => {
    expect(suggestName(OS_PROFILES.find((p) => p.id === 'other'), null, new Set())).toBe('vm');
  });
});
