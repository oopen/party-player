import { describe, expect, it } from 'vitest';
import {
	DEFAULT_LOCALE,
	LOCALE_STORAGE_KEY,
	createTranslator,
	detectLocale,
	enMessages,
	flattenCatalog,
	formatDate,
	formatNumber,
	formatRelativeTime,
	interpolate,
	loadStoredLocale,
	persistLocale,
	resolveLocale,
	t,
	tPlural
} from '../src/i18n';
import { en } from '../src/i18n/en';

describe('i18n catalog and translator', () => {
	it('flattens namespaced catalog keys and interpolates placeholders', () => {
		expect(enMessages['guest.search.title']).toBe('Search music');
		expect(flattenCatalog({ a: { b: 'x' } })).toEqual({ 'a.b': 'x' });
		expect(interpolate('Hello {name}, {count} left', { name: 'Ava', count: 2 })).toBe(
			'Hello Ava, 2 left'
		);
		expect(interpolate('Missing {value}', { value: null })).toBe('Missing ');
		expect(t('common.appName')).toBe('Party Player');
		expect(t('guest.queue.trackCount' as never, { count: 4 })).toBe('guest.queue.trackCount');
	});

	it('supports Intl plural selection with fallback and overrides', () => {
		const translator = createTranslator({ messages: enMessages, locale: 'en' });
		expect(translator.tPlural('queue.trackCount', 1)).toBe('1 track');
		expect(translator.tPlural('queue.trackCount', 3)).toBe('3 tracks');
		expect(tPlural('guest.search.resultsCount', 1, { visible: 1 })).toContain('1');
		const custom = createTranslator({
			messages: { ...enMessages, 'custom.items.other': '{count} items' },
			locale: 'en'
		});
		expect(custom.tPlural('custom.items', 2)).toBe('2 items');
		expect(custom.t('does.not.exist' as never)).toBe('does.not.exist');
	});

	it('resolves locales, persists them safely and formats Intl values', () => {
		expect(DEFAULT_LOCALE).toBe('en');
		expect(resolveLocale(['fr-FR', 'en-US'])).toBe('en');
		expect(resolveLocale(['en-GB'])).toBe('en');
		expect(resolveLocale(['zz'])).toBe('en');
		expect(detectLocale(['en-US'])).toBe('en');
		const store = new Map<string, string>();
		const storage = {
			getItem: (key: string) => store.get(key) ?? null,
			setItem: (key: string, value: string) => {
				store.set(key, value);
			},
			removeItem: (key: string) => {
				store.delete(key);
			}
		};
		expect(loadStoredLocale(storage)).toBeNull();
		persistLocale('en-US', storage);
		expect(store.get(LOCALE_STORAGE_KEY)).toBe('en');
		expect(loadStoredLocale(storage)).toBe('en');
		expect(
			formatDate(new Date(2026, 0, 15), { year: 'numeric', month: 'long', day: 'numeric' }, 'en')
		).toContain('2026');
		expect(formatNumber(1234.5, { maximumFractionDigits: 0 }, 'en')).toMatch(/1,235|1235/);
		expect(formatRelativeTime(new Date(Date.now() - 2 * 60 * 60 * 1000))).toMatch(
			/2 hours ago|2 hr/
		);
	});

	it('keeps all English catalog values non-empty strings', () => {
		const entries = Object.entries(enMessages);
		expect(entries.length).toBeGreaterThan(100);
		for (const [key, value] of entries) {
			expect(typeof value, key).toBe('string');
			expect(value.trim().length, key).toBeGreaterThan(0);
		}
		expect(Object.keys(en)).toContain('guest');
	});
});
