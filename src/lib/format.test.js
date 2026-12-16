import { describe, it, expect } from 'vitest';
import { fmtMem, fmtRate } from './store.svelte.js';

describe('fmtMem (input in KiB)', () => {
  it('shows MiB below one GiB and GiB above', () => {
    expect(fmtMem(512 * 1024)).toBe('512 MiB');
    expect(fmtMem(1024 * 1024)).toBe('1.0 GiB');
    expect(fmtMem(4 * 1024 * 1024)).toBe('4.0 GiB');
  });
  it('drops the decimal from 10 GiB up', () => {
    expect(fmtMem(16 * 1024 * 1024)).toBe('16 GiB');
  });
});

describe('fmtRate (input in bytes per second)', () => {
  it('scales through the units', () => {
    expect(fmtRate(0)).toBe('0 B/s');
    expect(fmtRate(1536)).toBe('1.5 KB/s');
    expect(fmtRate(50 * 1024 * 1024)).toBe('50 MB/s');
  });
  it('stops at GB/s', () => {
    expect(fmtRate(5 * 1024 ** 4)).toBe('5120 GB/s');
  });
});
