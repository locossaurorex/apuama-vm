import { describe, it, expect } from 'vitest';
import { inSavedOrder } from './store.svelte.js';

const ids = (hosts) => hosts.map((h) => h.id);

describe('inSavedOrder', () => {
  const saved = ['qemu:///system', 'qemu+ssh://nas/system', 'qemu+tls://nas/system'];
  it('is the same whichever host answers first', () => {
    const [a, b, c] = saved.map((id) => ({ id }));
    for (const arrival of [[a, b, c], [c, b, a], [b, c, a]]) expect(ids(inSavedOrder(arrival, saved))).toEqual(saved);
  });
  it('leaves room for a host that is down and puts unsaved ones last', () => {
    expect(ids(inSavedOrder([{ id: 'x' }, { id: saved[2] }, { id: saved[0] }], saved))).toEqual([saved[0], saved[2], 'x']);
  });
});
