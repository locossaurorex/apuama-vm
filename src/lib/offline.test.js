import { describe, it, expect, vi, afterEach } from 'vitest';

const LOCAL = 'qemu:///system', NAS = 'qemu+tcp://nas/system';
let failNas;
vi.mock('./api.js', () => ({ api: {
  connect: vi.fn((uri) => (uri === NAS ? new Promise((_, no) => { failNas = () => no('No route to host'); }) : Promise.resolve({ id: uri }))),
  listDomains: vi.fn(() => Promise.resolve([])),
  disconnect: vi.fn(() => Promise.reject('not connected')),
} }));
import { api } from './api.js';
import { app, start, offlineUris, removeConnection } from './store.svelte.js';

afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); });

describe('a saved host that is down', () => {
  it('does not hold back the others, is listed as offline, and can be removed', async () => {
    vi.useFakeTimers();
    const store = { 'apuama.connections': JSON.stringify([NAS, LOCAL]) };
    vi.stubGlobal('localStorage', { getItem: (k) => store[k] ?? null, setItem: (k, v) => { store[k] = v; } });

    const started = start();
    await vi.advanceTimersByTimeAsync(2100);
    expect(app.connecting[NAS]).toBe(true);
    expect(api.listDomains.mock.calls.length).toBeGreaterThan(1); // the local host is already being polled

    failNas();
    await started;
    expect(app.connecting[NAS]).toBeUndefined();
    expect(offlineUris()).toEqual([NAS]);

    await removeConnection(NAS);
    expect(offlineUris()).toEqual([]);
    expect(JSON.parse(store['apuama.connections'])).toEqual([LOCAL]);
  });
});
