// @vitest-environment jsdom
// Opens the real screens on a fake backend: a component that throws, calls a command that does not
// exist or shows an untranslated key fails here. It does not see layout, consoles or libvirt itself.
import { describe, it, expect, vi, beforeAll, beforeEach, afterEach } from 'vitest';
import { readFileSync, readdirSync } from 'node:fs';
import { mount, unmount, flushSync } from 'svelte';
import { mockIPC, clearMocks } from '@tauri-apps/api/mocks';
import App from '../App.svelte';
import { app, friendlyError } from './store.svelte.js';
import { i18n, t } from './i18n.svelte.js';
import { fakeBackend, shapes, CONN, ON, OFF } from './fakeBackend.js';

// jsdom calls itself version 4.0, which sends spice-html5 down its Netscape 4 path
vi.hoisted(() => Object.defineProperty(navigator, 'appVersion', { value: '5.0' }));

let ui, calls, unknown, fail;
const text = () => document.body.textContent;
const settle = async () => { for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r)); flushSync(); };
const button = (label, root = document) => {
  const b = [...root.querySelectorAll('button')].find((x) => [x.textContent.trim(), x.title, x.getAttribute('aria-label')].includes(label));
  if (!b) throw new Error(`no button "${label}"`);
  return b;
};
const click = async (label, root) => { button(label, root).click(); await settle(); };
const called = (cmd) => calls.filter(([c]) => c === cmd).map(([, a]) => a);
async function openVm(uuid, tab) { app.hostView = null; app.selected = { connId: CONN, uuid }; app.tab = tab; await settle(); }

beforeAll(() => {
  // browser APIs jsdom does not have
  vi.stubGlobal('ResizeObserver', class { observe() {} unobserve() {} disconnect() {} });
  window.matchMedia ??= () => ({ matches: false, addEventListener() {}, removeEventListener() {} });
});
beforeEach(async () => {
  vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] }); // no background polling
  calls = []; unknown = []; fail = {};
  mockIPC((cmd, args) => fakeBackend(calls, unknown, fail)(cmd, args), { shouldMockEvents: true });
  localStorage.clear();
  Object.assign(app, { hosts: [], domains: {}, selected: null, tab: 'overview', toasts: [], wizard: null, hostView: null });
  ui = mount(App, { target: document.body });
  await settle();
});
afterEach(async () => {
  await unmount(ui);
  await settle();
  clearMocks();
  vi.useRealTimers();
  expect(unknown).toEqual([]);
});

const RAW_KEY = /\b(common|state|nav|dash|act|conn|tab|ser|vm|hw|st|net|snap|pt|wiz|media|con|mig|err|usb|guest|about|cmd)\.[a-z]\w+/;
const clean = () => {
  expect(app.toasts.map((x) => x.msg)).toEqual([]);
  expect(text()).not.toMatch(RAW_KEY);
};

describe.each(['en', 'pt-BR', 'es'])('every screen opens (%s)', (locale) => {
  beforeEach(() => { i18n.locale = locale; flushSync(); });

  it('overview', () => { expect(text()).toContain('testhost'); expect(text()).toContain('web'); clean(); });
  it.each(['overview', 'console', 'serial', 'hardware', 'snapshots', 'xml'])('VM tab: %s', async (tab) => {
    for (const uuid of [ON, OFF]) { await openVm(uuid, tab); expect(document.querySelector('.detail .body').children.length).toBeGreaterThan(0); clean(); }
  });
  it.each([['storage', 'web.qcow2'], ['networks', '192.168.122.1']])('host page: %s', async (page, shown) => {
    app.hostView = { connId: CONN, page }; await settle();
    expect(text()).toContain(shown); clean();
  });
  it('new VM wizard', async () => { app.wizard = CONN; await settle(); expect(text()).toContain('Alpine Linux'); clean(); });
  it('connection dialog', async () => { await click(t('nav.newConnection')); expect(text()).toContain(t('conn.ssh')); clean(); });
});

describe('actions', () => {
  beforeEach(() => { i18n.locale = 'en'; flushSync(); });

  it('removing a DIMM from a running VM asks first', async () => {
    await openVm(ON, 'hardware');
    await click(t('hw.removeDimm'));
    expect(called('remove_dimm')).toEqual([]);
    await click(t('common.cancel'));
    expect(called('remove_dimm')).toEqual([]);
    await click(t('hw.removeDimm'));
    await click(t('common.remove'), document.querySelector('.dlg'));
    expect(called('remove_dimm')).toEqual([{ connId: CONN, uuid: ON, sizeMib: 512 }]);
  });
  it('a backend error is explained', async () => {
    fail.remove_dimm = 'the guest did not release the DIMM';
    await openVm(OFF, 'hardware');
    await click(t('hw.removeDimm'));
    expect(app.toasts[0].msg).toContain(t('err.dimmBusy'));
  });
  it('network disks show their whole address', async () => {
    await openVm(ON, 'hardware');
    expect(text()).toContain('iscsi://10.0.0.1:3260/iqn.test:disk/0');
  });
  it.each([
    ["disk vda is on the network, so it can't be copied", 'err.diskNet'],
    ["disk vda is not a file, so it can't be moved", 'err.diskNotFile'],
    ["cannot create 'tank/v': out of space", 'err.vgFull'],
    ["unable to execute QEMU command 'block_resize': Cannot grow device files", 'err.blockGrow'],
  ])('explains: %s', (raw, key) => expect(friendlyError(raw)).toContain(t(key, { v: 'vda' })));
  it('iSCSI volumes cannot be cloned or deleted', async () => {
    app.hostView = { connId: CONN, page: 'storage' }; await settle();
    expect(() => button(t('st.cloneVol'))).not.toThrow();
    [...document.querySelectorAll('.pool')].find((p) => p.textContent.includes('san')).click(); await settle();
    expect(() => button(t('st.cloneVol'))).toThrow();
  });
});

describe('the fake backend matches the Rust one', () => {
  const dir = 'src-tauri/src/';
  const rust = readdirSync(dir).filter((f) => f.endsWith('.rs')).map((f) => readFileSync(dir + f, 'utf8')).join('\n');

  it.each(Object.keys(shapes))('%s has the same fields', (name) => {
    const body = rust.match(new RegExp(`struct ${name} \\{\\n([\\s\\S]*?)\\n\\}`))[1];
    const fields = [...body.matchAll(/^\s+(?:pub(?:\(crate\))? )?(\w+):/gm)].map((m) => m[1]);
    expect(Object.keys(shapes[name]).sort()).toEqual(fields.sort());
  });
  it('every command the frontend calls is registered', () => {
    const registered = readFileSync(dir + 'lib.rs', 'utf8').match(/generate_handler!\[([\s\S]*?)\]/)[1];
    const used = [...readFileSync('src/lib/api.js', 'utf8').matchAll(/invoke\('(\w+)'/g)].map((m) => m[1]);
    expect(used.filter((c) => !new RegExp(`\\b${c}\\b`).test(registered))).toEqual([]);
  });
});
