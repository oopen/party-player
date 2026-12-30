import { enMessages, flattenCatalog, type Catalog, type MessageKey } from './en';

export { en, enMessages, flattenCatalog } from './en';
export type { Catalog, MessageKey } from './en';

export const DEFAULT_LOCALE = 'en';
export const SUPPORTED_LOCALES: readonly string[] = ['en'];
export const LOCALE_STORAGE_KEY = 'party-player.locale';

export type MessageParams = Record<string, string | number | null | undefined>;

export interface TranslatorOptions {
	messages?: Catalog;
	fallbackMessages?: Catalog;
	locale?: string;
}

export interface Translator {
	readonly locale: string;
	readonly messages: Catalog;
	t(key: MessageKey | string, params?: MessageParams): string;
	tPlural(baseKey: string, count: number, params?: MessageParams): string;
	has(key: string): boolean;
	formatDate(value: Date | number | string, options?: Intl.DateTimeFormatOptions): string;
	formatTime(value: Date | number | string, options?: Intl.DateTimeFormatOptions): string;
	formatNumber(value: number, options?: Intl.NumberFormatOptions): string;
	formatRelativeTime(value: Date | number, now?: number): string;
}

const PLACEHOLDER = /\{(\w+)\}/g;

export function interpolate(template: string, params?: MessageParams): string {
	if (!params) return template;
	return template.replace(PLACEHOLDER, (_match, name: string) => {
		const value = params[name];
		return value == null ? '' : String(value);
	});
}

function toDate(value: Date | number | string): Date | null {
	const date = value instanceof Date ? value : new Date(value);
	return Number.isNaN(date.getTime()) ? null : date;
}

/** Resolves a locale tag against supported locales, falling back to English. */
export function resolveLocale(
	candidates: readonly (string | null | undefined)[] = [],
	supported: readonly string[] = SUPPORTED_LOCALES,
	fallback = DEFAULT_LOCALE
): string {
	const normalizedSupported = supported.map((locale) => locale.toLowerCase());
	for (const raw of candidates) {
		if (typeof raw !== 'string') continue;
		const trimmed = raw.trim();
		if (!trimmed) continue;
		let canonical = trimmed;
		try {
			canonical = Intl.getCanonicalLocales(trimmed)[0] ?? trimmed;
		} catch {
			// Invalid BCP 47 tag; keep the trimmed value for the prefix check below.
		}
		const lower = canonical.toLowerCase();
		const exact = normalizedSupported.find((locale) => locale === lower);
		if (exact) {
			return supported[normalizedSupported.indexOf(exact)] ?? fallback;
		}
		const base = lower.split('-')[0];
		const prefix = normalizedSupported.find((locale) => locale.split('-')[0] === base);
		if (prefix) {
			return supported[normalizedSupported.indexOf(prefix)] ?? fallback;
		}
	}
	return fallback;
}

/** Detects the preferred locale from browser language candidates, defaulting to English. */
export function detectLocale(languages?: readonly string[] | null): string {
	if (languages && languages.length > 0) return resolveLocale(languages);
	if (typeof navigator !== 'undefined' && Array.isArray(navigator.languages)) {
		return resolveLocale(navigator.languages);
	}
	if (typeof navigator !== 'undefined' && typeof navigator.language === 'string') {
		return resolveLocale([navigator.language]);
	}
	return DEFAULT_LOCALE;
}

export interface LocaleStorage {
	getItem(key: string): string | null;
	setItem(key: string, value: string): void;
	removeItem(key: string): void;
}

/** Reads a persisted locale from storage (best-effort, never throws). */
export function loadStoredLocale(storage?: LocaleStorage | null): string | null {
	const store = storage ?? (typeof localStorage !== 'undefined' ? localStorage : null);
	if (!store) return null;
	try {
		const raw = store.getItem(LOCALE_STORAGE_KEY);
		if (!raw) return null;
		return resolveLocale([raw]);
	} catch {
		return null;
	}
}

/** Persists a resolved locale to storage (best-effort, never throws). */
export function persistLocale(locale: string, storage?: LocaleStorage | null): string {
	const resolved = resolveLocale([locale]);
	const store = storage ?? (typeof localStorage !== 'undefined' ? localStorage : null);
	if (!store) return resolved;
	try {
		store.setItem(LOCALE_STORAGE_KEY, resolved);
	} catch {
		// Storage can be unavailable in private modes; the in-memory locale still works.
	}
	return resolved;
}

export function formatDate(
	value: Date | number | string,
	options: Intl.DateTimeFormatOptions = { year: 'numeric', month: 'short', day: 'numeric' },
	locale = DEFAULT_LOCALE
): string {
	const date = toDate(value);
	if (!date) return '';
	try {
		return new Intl.DateTimeFormat(resolveLocale([locale]), options).format(date);
	} catch {
		return '';
	}
}

export function formatTime(
	value: Date | number | string,
	options: Intl.DateTimeFormatOptions = { hour: '2-digit', minute: '2-digit' },
	locale = DEFAULT_LOCALE
): string {
	return formatDate(value, options, locale);
}

export function formatNumber(
	value: number,
	options?: Intl.NumberFormatOptions,
	locale = DEFAULT_LOCALE
): string {
	if (!Number.isFinite(value)) return '';
	try {
		return new Intl.NumberFormat(resolveLocale([locale]), options).format(value);
	} catch {
		return String(value);
	}
}

const RELATIVE_UNITS: Array<[Intl.RelativeTimeFormatUnit, number]> = [
	['year', 365 * 24 * 60 * 60 * 1000],
	['month', 30 * 24 * 60 * 60 * 1000],
	['week', 7 * 24 * 60 * 60 * 1000],
	['day', 24 * 60 * 60 * 1000],
	['hour', 60 * 60 * 1000],
	['minute', 60 * 1000],
	['second', 1000]
];

/** Formats a timestamp relative to now using `Intl.RelativeTimeFormat`. */
export function formatRelativeTime(
	value: Date | number,
	now: number = Date.now(),
	locale = DEFAULT_LOCALE
): string {
	const date = value instanceof Date ? value : new Date(value);
	if (Number.isNaN(date.getTime())) return '';
	const delta = date.getTime() - now;
	const abs = Math.abs(delta);
	if (abs < 1000) return 'now';
	let unit: Intl.RelativeTimeFormatUnit = 'second';
	let divisor = 1000;
	for (const [candidate, size] of RELATIVE_UNITS) {
		if (abs >= size) {
			unit = candidate;
			divisor = size;
			break;
		}
	}
	const amount = Math.round(delta / divisor);
	try {
		return new Intl.RelativeTimeFormat(resolveLocale([locale]), { numeric: 'auto' }).format(
			amount,
			unit
		);
	} catch {
		return '';
	}
}

export function createTranslator(options: TranslatorOptions = {}): Translator {
	const locale = resolveLocale([options.locale]);
	const messages = options.messages ?? enMessages;
	const fallback = options.fallbackMessages ?? enMessages;
	const pluralRules = new Intl.PluralRules(locale);

	function lookup(key: string): string | undefined {
		if (Object.prototype.hasOwnProperty.call(messages, key)) return messages[key];
		if (Object.prototype.hasOwnProperty.call(fallback, key)) return fallback[key];
		return undefined;
	}

	function t(key: MessageKey | string, params?: MessageParams): string {
		const template = lookup(key) ?? key;
		return interpolate(template, params);
	}

	function tPlural(baseKey: string, count: number, params?: MessageParams): string {
		const category = pluralRules.select(count);
		const candidates = [`${baseKey}.${category}`, `${baseKey}.other`];
		if (category === 'one') candidates.push(`${baseKey}One`);
		candidates.push(`${baseKey}.one`, baseKey);
		for (const candidate of candidates) {
			const template = lookup(candidate);
			if (template != null) return interpolate(template, { ...params, count });
		}
		return interpolate(baseKey, { ...params, count });
	}

	return {
		get locale() {
			return locale;
		},
		messages,
		t,
		tPlural,
		has(key: string) {
			return lookup(key) != null;
		},
		formatDate(value, options) {
			return formatDate(value, options, locale);
		},
		formatTime(value, options) {
			return formatTime(value, options, locale);
		},
		formatNumber(value, options) {
			return formatNumber(value, options, locale);
		},
		formatRelativeTime(value, now) {
			return formatRelativeTime(value, now, locale);
		}
	};
}

/** Creates a catalog from nested English-source messages or a flat map. */
export function createCatalog(source: Record<string, unknown> = enMessages): Catalog {
	const hasNested = Object.values(source).some(
		(value) => value != null && typeof value === 'object' && !Array.isArray(value)
	);
	return hasNested ? flattenCatalog(source) : (source as Catalog);
}

const defaultTranslator = createTranslator();

export function t(key: MessageKey | string, params?: MessageParams): string {
	return defaultTranslator.t(key, params);
}

export function tPlural(baseKey: string, count: number, params?: MessageParams): string {
	return defaultTranslator.tPlural(baseKey, count, params);
}
