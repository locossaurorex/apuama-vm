import { describe, it, expect } from 'vitest';
import { friendlyError } from './store.svelte.js';
import { i18n } from './i18n.svelte.js';

describe('friendlyError', () => {
  it('explains a known libvirt error and keeps the original below it', () => {
    i18n.locale = 'en';
    const raw = "Cannot access storage file '/var/lib/x.qcow2': Permission denied";
    const out = friendlyError(raw);
    expect(out).toContain('/var/lib/x.qcow2');
    expect(out.endsWith(raw)).toBe(true);
    expect(out).not.toBe(raw);
  });
  it('translates backend messages into the UI language', () => {
    i18n.locale = 'pt-BR';
    expect(friendlyError('invalid NUMA node count')).not.toBe('invalid NUMA node count');
    expect(friendlyError('invalid Hyper-V flags')).not.toBe('invalid Hyper-V flags');
  });
  it('leaves an unknown message untouched', () => {
    i18n.locale = 'en';
    expect(friendlyError('something nobody anticipated')).toBe('something nobody anticipated');
  });
});
