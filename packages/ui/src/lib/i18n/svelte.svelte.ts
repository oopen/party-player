import { getContext, setContext } from 'svelte';
import {
	createTranslator,
	detectLocale,
	enMessages,
	loadStoredLocale,
	persistLocale,
	resolveLocale,
	type Catalog,
	type MessageKey,
	type MessageParams
} from '@party-player/shared';

export interface I18nContext {
	readonly locale: string;
	t(key: MessageKey | string, params?: MessageParams): string;
	tPlural(baseKey: string, count: number, params?: MessageParams): string;
	has(key: string): boolean;
	formatDate(value: Date | number | string, options?: Intl.DateTimeFormatOptions): string;
	formatTime(value: Date | number | string, options?: Intl.DateTimeFormatOptions): string;
	formatNumber(value: number, options?: Intl.NumberFormatOptions): string;
	formatRelativeTime(value: Date | number, now?: number): string;
	setLocale(locale: string): void;
}

const I18N_CONTEXT = Symbol('party-player-i18n');
const fallbackTranslator = createTranslator({ messages: enMessages, locale: 'en' });

const fallbackContext: I18nContext = {
	locale: 'en',
	t: (key, params) => fallbackTranslator.t(key, params),
	tPlural: (baseKey, count, params) => fallbackTranslator.tPlural(baseKey, count, params),
	has: (key) => fallbackTranslator.has(key),
	formatDate: (value, options) => fallbackTranslator.formatDate(value, options),
	formatTime: (value, options) => fallbackTranslator.formatTime(value, options),
	formatNumber: (value, options) => fallbackTranslator.formatNumber(value, options),
	formatRelativeTime: (value, now) => fallbackTranslator.formatRelativeTime(value, now),
	setLocale: () => {}
};

export interface CreateI18nOptions {
	locale?: string;
	messages?: Catalog;
	persist?: boolean;
}

/** Creates a reactive Svelte 5 i18n context backed by the shared translator. */
export function createI18n(options: CreateI18nOptions = {}): I18nContext {
	let locale = $state(resolveLocale([options.locale, loadStoredLocale(), detectLocale()]));
	const translator = $derived(
		createTranslator({ messages: options.messages ?? enMessages, locale })
	);

	return {
		get locale() {
			return locale;
		},
		t(key, params) {
			return translator.t(key, params);
		},
		tPlural(baseKey, count, params) {
			return translator.tPlural(baseKey, count, params);
		},
		has(key) {
			return translator.has(key);
		},
		formatDate(value, formatOptions) {
			return translator.formatDate(value, formatOptions);
		},
		formatTime(value, formatOptions) {
			return translator.formatTime(value, formatOptions);
		},
		formatNumber(value, formatOptions) {
			return translator.formatNumber(value, formatOptions);
		},
		formatRelativeTime(value, now) {
			return translator.formatRelativeTime(value, now);
		},
		setLocale(next) {
			const resolved = options.persist === false ? resolveLocale([next]) : persistLocale(next);
			locale = resolved;
			if (typeof document !== 'undefined') {
				document.documentElement.lang = resolved;
			}
		}
	};
}

export function provideI18n(options: CreateI18nOptions = {}): I18nContext {
	const context = createI18n(options);
	setContext(I18N_CONTEXT, context);
	if (typeof document !== 'undefined') {
		document.documentElement.lang = context.locale;
	}
	return context;
}

export function useI18n(): I18nContext {
	try {
		return getContext<I18nContext>(I18N_CONTEXT) ?? fallbackContext;
	} catch {
		return fallbackContext;
	}
}
