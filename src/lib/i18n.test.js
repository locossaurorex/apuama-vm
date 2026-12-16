import { describe, it, expect } from 'vitest';
import { DICTS } from './i18n.svelte.js';

const vars = (s) => [...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort().join();

describe('translations', () => {
  const en = DICTS.en;
  for (const loc of ['pt-BR', 'es']) {
    it(`${loc} has every English key`, () => {
      const missing = Object.keys(en).filter((k) => !(k in DICTS[loc]));
      expect(missing).toEqual([]);
    });
    it(`${loc} has no keys English lacks`, () => {
      const extra = Object.keys(DICTS[loc]).filter((k) => !(k in en));
      expect(extra).toEqual([]);
    });
    it(`${loc} keeps the {placeholders} of each string`, () => {
      const bad = Object.keys(en).filter((k) => k in DICTS[loc] && vars(en[k]) !== vars(DICTS[loc][k]));
      expect(bad).toEqual([]);
    });
    it(`${loc} has no empty strings`, () => {
      expect(Object.entries(DICTS[loc]).filter(([, v]) => !String(v).trim()).map(([k]) => k)).toEqual([]);
    });
  }
});
