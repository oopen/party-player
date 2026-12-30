/**
 * Bundled public funding, contributor and supporter data for the Master app (spec 025).
 *
 * Everything here is local and deterministic: the app never fetches funding data at
 * runtime. The JSON snapshots under `lib/funding/` are embedded at build time, validated
 * defensively and reduced to an allowlisted, privacy-safe display model. Invalid or
 * private entries are dropped instead of being rendered.
 */
import type { SupportBlockedReason, SupportPromptState } from './api';
import type { MessageKey } from './i18n';
import rawConfig from './funding/config.json';
import rawContributors from './funding/contributors.json';
import rawSupporters from './funding/supporters.json';

export const FUNDING_SCHEMA_VERSION = 1;

export type FundingChannelId =
	'github_sponsors' | 'ko_fi' | 'liberapay' | 'open_collective' | 'buy_me_a_coffee';

export type SupporterPlatform = 'github_sponsors' | 'liberapay' | 'open_collective';

export interface FundingProviderDefinition {
	id: FundingChannelId;
	fundingKey: string;
	label: string;
	description: string;
	labelKey: MessageKey;
	descriptionKey: MessageKey;
	host: string;
	usernamePattern: RegExp;
}

export interface SupporterPlatformDefinition {
	id: SupporterPlatform;
	label: string;
	labelKey: MessageKey;
	host: string;
	usernamePattern: RegExp;
}

export const FUNDING_PROVIDERS: readonly FundingProviderDefinition[] = [
	{
		id: 'github_sponsors',
		fundingKey: 'github',
		label: 'GitHub Sponsors',
		description: 'Recurring sponsorship through GitHub Sponsors.',
		labelKey: 'funding.provider.github_sponsors.label',
		descriptionKey: 'funding.provider.github_sponsors.description',
		host: 'github.com',
		usernamePattern: /^[A-Za-z0-9](?:[A-Za-z0-9-]{0,37}[A-Za-z0-9])?$/
	},
	{
		id: 'ko_fi',
		fundingKey: 'ko_fi',
		label: 'Ko-fi',
		description: 'One-time or recurring tip on Ko-fi.',
		labelKey: 'funding.provider.ko_fi.label',
		descriptionKey: 'funding.provider.ko_fi.description',
		host: 'ko-fi.com',
		usernamePattern: /^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$/
	},
	{
		id: 'liberapay',
		fundingKey: 'liberapay',
		label: 'Liberapay',
		description: 'Recurring donation through Liberapay.',
		labelKey: 'funding.provider.liberapay.label',
		descriptionKey: 'funding.provider.liberapay.description',
		host: 'liberapay.com',
		usernamePattern: /^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$/
	},
	{
		id: 'open_collective',
		fundingKey: 'open_collective',
		label: 'Open Collective',
		description: 'Support the project through Open Collective.',
		labelKey: 'funding.provider.open_collective.label',
		descriptionKey: 'funding.provider.open_collective.description',
		host: 'opencollective.com',
		usernamePattern: /^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$/
	},
	{
		id: 'buy_me_a_coffee',
		fundingKey: 'buy_me_a_coffee',
		label: 'Buy Me a Coffee',
		description: 'Buy the maintainers a coffee.',
		labelKey: 'funding.provider.buy_me_a_coffee.label',
		descriptionKey: 'funding.provider.buy_me_a_coffee.description',
		host: 'buymeacoffee.com',
		usernamePattern: /^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$/
	}
] as const;

export const FUNDING_CHANNEL_ORDER: readonly FundingChannelId[] = FUNDING_PROVIDERS.map(
	(provider) => provider.id
);

export const FUNDING_PROVIDER_BY_ID: Record<FundingChannelId, FundingProviderDefinition> = {
	github_sponsors: FUNDING_PROVIDERS[0],
	ko_fi: FUNDING_PROVIDERS[1],
	liberapay: FUNDING_PROVIDERS[2],
	open_collective: FUNDING_PROVIDERS[3],
	buy_me_a_coffee: FUNDING_PROVIDERS[4]
};

export const SUPPORTER_PLATFORMS: readonly SupporterPlatform[] = [
	'github_sponsors',
	'liberapay',
	'open_collective'
];

export const SUPPORTER_PLATFORM_DEFINITIONS: readonly SupporterPlatformDefinition[] = [
	{
		id: 'github_sponsors',
		label: 'GitHub Sponsors',
		labelKey: 'funding.provider.github_sponsors.label',
		host: 'github.com',
		usernamePattern: /^[A-Za-z0-9](?:[A-Za-z0-9-]{0,37}[A-Za-z0-9])?$/
	},
	{
		id: 'liberapay',
		label: 'Liberapay',
		labelKey: 'funding.provider.liberapay.label',
		host: 'liberapay.com',
		usernamePattern: /^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$/
	},
	{
		id: 'open_collective',
		label: 'Open Collective',
		labelKey: 'funding.provider.open_collective.label',
		host: 'opencollective.com',
		usernamePattern: /^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$/
	}
] as const;

export const SUPPORTER_PLATFORM_BY_ID: Record<SupporterPlatform, SupporterPlatformDefinition> = {
	github_sponsors: SUPPORTER_PLATFORM_DEFINITIONS[0],
	liberapay: SUPPORTER_PLATFORM_DEFINITIONS[1],
	open_collective: SUPPORTER_PLATFORM_DEFINITIONS[2]
};

/** Official repository links used by the non-financial help actions. */
export const PROJECT_LINKS = {
	repository: 'https://github.com/oOpen/party-player',
	issues: 'https://github.com/oOpen/party-player/issues',
	discussions: 'https://github.com/oOpen/party-player/discussions',
	contributing: 'https://github.com/oOpen/party-player/blob/main/CONTRIBUTING.md'
} as const;

export interface FundingChannel {
	id: FundingChannelId;
	url: string;
	username: string;
	label: string;
	labelKey: MessageKey;
	description: string;
	descriptionKey: MessageKey;
}

export interface FundingContributor {
	name: string;
	role: string | null;
	url: string | null;
}

export interface FundingSupporter {
	platform: SupporterPlatform;
	name: string;
	url: string | null;
}

export interface ParsedFundingConfig {
	valid: boolean;
	channels: FundingChannel[];
	updatedAt: string | null;
	configured: boolean;
}

export interface ParsedContributors {
	valid: boolean;
	contributors: FundingContributor[];
}

export interface ParsedSupporters {
	valid: boolean;
	supporters: FundingSupporter[];
	updatedAt: string | null;
}

export interface FundingData {
	schemaVersion: number;
	channels: FundingChannel[];
	contributors: FundingContributor[];
	supporters: FundingSupporter[];
	configured: boolean;
	configUpdatedAt: string | null;
	supportersUpdatedAt: string | null;
}

export const EMAIL_PATTERN = /[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}/;
const CONTROL_CHAR_PATTERN = /[\u0000-\u001f\u007f]/;
const CONTROL_CHAR_GLOBAL_PATTERN = /[\u0000-\u001f\u007f]/g;
const PLACEHOLDER_WORD_PATTERN =
	/(?:^|[^a-z0-9])(?:tbd|todo|fixme|replace[_-]?me|change[_-]?me|placeholder)(?:[^a-z0-9]|$)/i;
const PLACEHOLDER_IDENTIFIER_PATTERN =
	/^(?:username|user|handle|your[_-]?(?:username|handle|name|account|site|link)|yourname|your-name|replace[_-]?me|tbd|todo|placeholder)$/i;
const SENSITIVE_KEY_PATTERN =
	/(?:e-?mail|amount|tier|transaction|payment|payer|customer|private|secret|token|password|passwd|api[_-]?key|tax|invoice|receipt|iban|phone|address|card|cvv|credential)/i;

export const SECRET_PATTERNS: readonly { label: string; pattern: RegExp }[] = [
	{ label: 'GitHub token', pattern: /gh[pousr]_[A-Za-z0-9]{20,}/ },
	{ label: 'GitHub fine-grained token', pattern: /github_pat_[A-Za-z0-9_]{20,}/ },
	{ label: 'private key', pattern: /-----BEGIN (?:[A-Z0-9 ]+ )?PRIVATE KEY-----/ },
	{ label: 'AWS access key', pattern: /AKIA[0-9A-Z]{16}/ },
	{ label: 'Slack token', pattern: /xox[baprs]-[A-Za-z0-9-]{10,}/ },
	{ label: 'bearer token', pattern: /\bBearer\s+[A-Za-z0-9._~+/=-]{20,}/i }
];

function isPlainObject(value: unknown): value is Record<string, unknown> {
	return value !== null && typeof value === 'object' && !Array.isArray(value);
}

function isChannelId(value: unknown): value is FundingChannelId {
	return (
		typeof value === 'string' && Object.prototype.hasOwnProperty.call(FUNDING_PROVIDER_BY_ID, value)
	);
}

function isSupporterPlatform(value: unknown): value is SupporterPlatform {
	return (
		typeof value === 'string' &&
		Object.prototype.hasOwnProperty.call(SUPPORTER_PLATFORM_BY_ID, value)
	);
}

function hasOnlyAllowedKeys(record: Record<string, unknown>, allowed: readonly string[]): boolean {
	return Object.keys(record).every((key) => allowed.includes(key));
}

function hasSecretLikeValue(value: string): boolean {
	return SECRET_PATTERNS.some(({ pattern }) => pattern.test(value));
}

function containsPrivacyViolation(value: unknown): boolean {
	if (typeof value === 'string') {
		return EMAIL_PATTERN.test(value) || hasSecretLikeValue(value);
	}
	if (Array.isArray(value)) return value.some(containsPrivacyViolation);
	if (isPlainObject(value)) {
		return Object.entries(value).some(
			([key, child]) => SENSITIVE_KEY_PATTERN.test(key) || containsPrivacyViolation(child)
		);
	}
	return false;
}

export function hasPlaceholderText(value: unknown): boolean {
	if (typeof value !== 'string') return false;
	const trimmed = value.trim();
	if (!trimmed) return true;
	if (/[<>]/.test(trimmed)) return true;
	if (PLACEHOLDER_WORD_PATTERN.test(trimmed)) return true;
	if (PLACEHOLDER_IDENTIFIER_PATTERN.test(trimmed)) return true;
	if (/your[-_ ]?(?:username|handle|name|account|site|link)/i.test(trimmed)) return true;
	return false;
}

export function hasPlaceholderUrl(value: unknown): boolean {
	if (typeof value !== 'string') return false;
	if (hasPlaceholderText(value)) return true;
	const lower = value.toLowerCase();
	if (/(?:^|[./@-])(?:example\.(?:com|org|net|test)|localhost)(?:$|[/:?#])/.test(lower)) {
		return true;
	}
	if (
		/(?:^|\/)(?:username|handle|your[-_]?(?:username|handle|name)|replace[_-]?me|tbd|todo|placeholder)(?:\/|$)/i.test(
			lower
		)
	) {
		return true;
	}
	return false;
}

export function cleanDisplayName(value: unknown, maxLength = 120): string | null {
	if (typeof value !== 'string') return null;
	const cleaned = value.replace(CONTROL_CHAR_GLOBAL_PATTERN, ' ').replace(/\s+/g, ' ').trim();
	if (!cleaned || cleaned.length > maxLength) return null;
	if (EMAIL_PATTERN.test(cleaned)) return null;
	if (hasPlaceholderText(cleaned)) return null;
	if (hasSecretLikeValue(cleaned)) return null;
	return cleaned;
}

type ParsedSafeUrl =
	{ ok: true; url: URL; host: string; normalizedPath: string } | { ok: false; errors: string[] };

export function parseSafeHttpsUrl(raw: unknown): ParsedSafeUrl {
	if (typeof raw !== 'string') return { ok: false, errors: ['must be a string URL'] };
	if (!raw) return { ok: false, errors: ['must not be empty'] };
	if (raw !== raw.trim()) return { ok: false, errors: ['must not have surrounding whitespace'] };
	if (raw.length > 2048) return { ok: false, errors: ['is too long'] };
	if (CONTROL_CHAR_PATTERN.test(raw) || /\s/.test(raw) || raw.includes('\\')) {
		return {
			ok: false,
			errors: ['must not contain whitespace, control characters, or backslashes']
		};
	}
	if (EMAIL_PATTERN.test(raw)) return { ok: false, errors: ['must not contain an email address'] };
	if (hasSecretLikeValue(raw)) {
		return { ok: false, errors: ['must not contain a secret-like value'] };
	}
	if (hasPlaceholderUrl(raw)) return { ok: false, errors: ['must not use a placeholder URL'] };
	if (raw.includes('?') || raw.includes('#')) {
		return { ok: false, errors: ['must not include query parameters or fragments'] };
	}

	let parsed: URL;
	try {
		parsed = new URL(raw);
	} catch {
		return { ok: false, errors: ['must be a valid URL'] };
	}
	if (parsed.protocol !== 'https:') return { ok: false, errors: ['must use HTTPS'] };
	const authority = /^https:\/\/([^/?#]+)/i.exec(raw)?.[1] ?? '';
	if (authority.includes('@') || parsed.username || parsed.password) {
		return { ok: false, errors: ['must not contain credentials'] };
	}
	if (authority.includes(':') || parsed.port) {
		return { ok: false, errors: ['must not specify a port'] };
	}

	const host = parsed.hostname.toLowerCase();
	if (
		!host ||
		host.includes(':') ||
		host.startsWith('[') ||
		/^\d+(?:\.\d+){3}$/.test(host) ||
		!host.includes('.')
	) {
		return { ok: false, errors: ['must use a public hostname'] };
	}
	if (host === 'localhost' || host.endsWith('.localhost') || host.endsWith('.local')) {
		return { ok: false, errors: ['must use a public hostname'] };
	}
	return {
		ok: true,
		url: parsed,
		host,
		normalizedPath: parsed.pathname.replace(/\/$/, '')
	};
}

export type ChannelUrlValidation =
	{ ok: true; url: string; host: string; username: string } | { ok: false; errors: string[] };

export function validateChannelUrl(channelId: string, raw: unknown): ChannelUrlValidation {
	if (!isChannelId(channelId)) {
		return { ok: false, errors: [`unknown channel id "${channelId}"`] };
	}
	const definition = FUNDING_PROVIDER_BY_ID[channelId];
	const safe = parseSafeHttpsUrl(raw);
	if (!safe.ok) return safe;
	if (safe.host !== definition.host) {
		return { ok: false, errors: [`host must be ${definition.host}`] };
	}
	let username: string;
	if (channelId === 'github_sponsors') {
		const match = /^\/sponsors\/([^/]+)$/.exec(safe.normalizedPath);
		if (!match) return { ok: false, errors: ['path must be /sponsors/<username>'] };
		username = match[1];
	} else {
		const match = /^\/([^/]+)$/.exec(safe.normalizedPath);
		if (!match) return { ok: false, errors: ['path must be /<username>'] };
		username = match[1];
	}
	if (!definition.usernamePattern.test(username)) {
		return { ok: false, errors: ['username has an invalid format'] };
	}
	if (hasPlaceholderText(username)) {
		return { ok: false, errors: ['username must not be a placeholder'] };
	}
	return {
		ok: true,
		url: `https://${definition.host}${safe.normalizedPath}`,
		host: definition.host,
		username
	};
}

export function validateSupporterUrl(platform: string, raw: unknown): ChannelUrlValidation {
	if (!isSupporterPlatform(platform)) {
		return { ok: false, errors: [`unsupported supporter platform "${platform}"`] };
	}
	const definition = SUPPORTER_PLATFORM_BY_ID[platform];
	const safe = parseSafeHttpsUrl(raw);
	if (!safe.ok) return safe;
	if (safe.host !== definition.host) {
		return { ok: false, errors: [`host must be ${definition.host}`] };
	}
	if (platform === 'github_sponsors') {
		const match = /^(?:\/sponsors)?\/([^/]+)$/.exec(safe.normalizedPath);
		if (!match) return { ok: false, errors: ['path must be /<username> or /sponsors/<username>'] };
		const username = match[1];
		if (!definition.usernamePattern.test(username)) {
			return { ok: false, errors: ['username has an invalid format'] };
		}
		if (hasPlaceholderText(username)) {
			return { ok: false, errors: ['username must not be a placeholder'] };
		}
		return {
			ok: true,
			url: `https://github.com/${username}`,
			host: definition.host,
			username
		};
	}
	const match = /^\/([^/]+)$/.exec(safe.normalizedPath);
	if (!match) {
		return {
			ok: false,
			errors: [platform === 'liberapay' ? 'path must be /<username>' : 'path must be /<slug>']
		};
	}
	const value = match[1];
	if (!definition.usernamePattern.test(value)) {
		return {
			ok: false,
			errors: [
				platform === 'liberapay' ? 'username has an invalid format' : 'slug has an invalid format'
			]
		};
	}
	if (hasPlaceholderText(value)) {
		return {
			ok: false,
			errors: [
				platform === 'liberapay'
					? 'username must not be a placeholder'
					: 'slug must not be a placeholder'
			]
		};
	}
	return {
		ok: true,
		url: `https://${definition.host}/${value}`,
		host: definition.host,
		username: value
	};
}

export type PublicUrlValidation = { ok: true; url: string } | { ok: false; errors: string[] };

export function validatePublicProfileUrl(raw: unknown): PublicUrlValidation {
	const safe = parseSafeHttpsUrl(raw);
	if (!safe.ok) return safe;
	return { ok: true, url: safe.url.href.replace(/\/$/, '') };
}

/** Re-validates an external URL before rendering or opening it. */
export function safeExternalUrl(raw: unknown): string | null {
	const result = validatePublicProfileUrl(raw);
	return result.ok ? result.url : null;
}

/**
 * Opens an allowlisted HTTPS URL in a new browser context.
 *
 * The Master exposes no generic Tauri external-open command (only release URLs are
 * allowlisted for `open_update_url`), so funding UI renders validated anchors with
 * `target="_blank"` and `rel="noopener noreferrer"` like the rest of the app. This
 * helper uses the same anchor pattern for programmatic callers instead of `window.open`.
 */
export function openExternalUrl(raw: string): boolean {
	const safe = safeExternalUrl(raw);
	if (!safe || typeof window === 'undefined' || typeof document === 'undefined') return false;
	const body = document.body;
	if (!body) return false;
	const anchor = document.createElement('a');
	anchor.href = safe;
	anchor.target = '_blank';
	anchor.rel = 'noopener noreferrer';
	anchor.style.display = 'none';
	body.appendChild(anchor);
	anchor.click();
	anchor.remove();
	return true;
}

function isValidIsoTimestamp(value: unknown): boolean {
	if (typeof value !== 'string') return false;
	if (/^\d{4}-\d{2}-\d{2}$/.test(value)) {
		const [year, month, day] = value.split('-').map(Number);
		const date = new Date(Date.UTC(year, month - 1, day));
		return (
			date.getUTCFullYear() === year &&
			date.getUTCMonth() === month - 1 &&
			date.getUTCDate() === day
		);
	}
	if (!/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d{1,3})?Z$/.test(value)) return false;
	return !Number.isNaN(Date.parse(value));
}

function readOptionalTimestamp(value: unknown): string | null | undefined {
	if (value === undefined || value === null) return null;
	if (!isValidIsoTimestamp(value)) return undefined;
	return value as string;
}

export function parseFundingConfig(raw: unknown): ParsedFundingConfig {
	const invalid: ParsedFundingConfig = {
		valid: false,
		channels: [],
		updatedAt: null,
		configured: false
	};
	if (!isPlainObject(raw)) return invalid;
	if (!hasOnlyAllowedKeys(raw, ['schema_version', 'updated_at', 'channels'])) return invalid;
	if (raw.schema_version !== FUNDING_SCHEMA_VERSION) return invalid;
	const updatedAt = readOptionalTimestamp(raw.updated_at);
	if (updatedAt === undefined) return invalid;
	if (!Array.isArray(raw.channels)) return invalid;

	const configured = new Map<FundingChannelId, FundingChannel>();
	for (const entry of raw.channels) {
		if (!isPlainObject(entry)) continue;
		if (!hasOnlyAllowedKeys(entry, ['id', 'enabled', 'username', 'url'])) continue;
		if (containsPrivacyViolation(entry)) continue;
		const channelId = entry.id;
		if (!isChannelId(channelId)) continue;
		if (typeof entry.enabled !== 'boolean' || !entry.enabled) continue;
		if (configured.has(channelId)) continue;
		if (entry.url === undefined || entry.url === null) continue;
		const checked = validateChannelUrl(channelId, entry.url);
		if (!checked.ok) continue;
		const provider = FUNDING_PROVIDER_BY_ID[channelId];

		let username = checked.username;
		if (entry.username !== undefined && entry.username !== null) {
			if (typeof entry.username !== 'string') continue;
			if (entry.username.trim() !== '') {
				if (entry.username !== entry.username.trim()) continue;
				if (!provider.usernamePattern.test(entry.username)) continue;
				if (hasPlaceholderText(entry.username)) continue;
				if (entry.username.toLowerCase() !== checked.username.toLowerCase()) continue;
				username = entry.username;
			}
		}

		configured.set(channelId, {
			id: channelId,
			url: checked.url,
			username,
			label: provider.label,
			labelKey: provider.labelKey,
			description: provider.description,
			descriptionKey: provider.descriptionKey
		});
	}

	const channels = FUNDING_CHANNEL_ORDER.map((id) => configured.get(id)).filter(
		(channel): channel is FundingChannel => Boolean(channel)
	);
	return {
		valid: true,
		channels,
		updatedAt,
		configured: channels.length > 0
	};
}

function compareText(left: string, right: string): number {
	return left < right ? -1 : left > right ? 1 : 0;
}

function compareContributors(left: FundingContributor, right: FundingContributor): number {
	return (
		compareText(left.name.toLowerCase(), right.name.toLowerCase()) ||
		compareText(left.name, right.name) ||
		compareText(left.role ?? '', right.role ?? '') ||
		compareText(left.url ?? '', right.url ?? '')
	);
}

function compareSupporters(left: FundingSupporter, right: FundingSupporter): number {
	return (
		compareText(left.platform, right.platform) ||
		compareText(left.name.toLowerCase(), right.name.toLowerCase()) ||
		compareText(left.name, right.name) ||
		compareText(left.url ?? '', right.url ?? '')
	);
}

export function parseContributors(raw: unknown): ParsedContributors {
	const invalid: ParsedContributors = { valid: false, contributors: [] };
	if (!isPlainObject(raw)) return invalid;
	if (!hasOnlyAllowedKeys(raw, ['schema_version', 'contributors'])) return invalid;
	if (raw.schema_version !== FUNDING_SCHEMA_VERSION) return invalid;
	if (!Array.isArray(raw.contributors)) return invalid;

	const seen = new Set<string>();
	const contributors: FundingContributor[] = [];
	for (const entry of raw.contributors) {
		if (!isPlainObject(entry)) continue;
		if (!hasOnlyAllowedKeys(entry, ['name', 'url', 'role'])) continue;
		if (containsPrivacyViolation(entry)) continue;
		const name = cleanDisplayName(entry.name, 120);
		if (!name) continue;
		let role: string | null = null;
		if (entry.role !== undefined && entry.role !== null) {
			role = cleanDisplayName(entry.role, 80);
			if (!role) continue;
		}
		let url: string | null = null;
		if (entry.url !== undefined && entry.url !== null) {
			const checked = validatePublicProfileUrl(entry.url);
			if (!checked.ok) continue;
			url = checked.url;
		}
		const key = `${name}\u0000${role ?? ''}\u0000${url ?? ''}`;
		if (seen.has(key)) continue;
		seen.add(key);
		contributors.push({ name, role, url });
	}
	contributors.sort(compareContributors);
	return { valid: true, contributors };
}

export function parseSupporters(raw: unknown): ParsedSupporters {
	const invalid: ParsedSupporters = { valid: false, supporters: [], updatedAt: null };
	if (!isPlainObject(raw)) return invalid;
	if (!hasOnlyAllowedKeys(raw, ['schema_version', 'updated_at', 'supporters'])) return invalid;
	if (raw.schema_version !== FUNDING_SCHEMA_VERSION) return invalid;
	if (!isValidIsoTimestamp(raw.updated_at)) return invalid;
	if (!Array.isArray(raw.supporters)) return invalid;

	const seen = new Set<string>();
	const supporters: FundingSupporter[] = [];
	for (const entry of raw.supporters) {
		if (!isPlainObject(entry)) continue;
		if (!hasOnlyAllowedKeys(entry, ['platform', 'name', 'url'])) continue;
		if (containsPrivacyViolation(entry)) continue;
		const platform = entry.platform;
		if (!isSupporterPlatform(platform)) continue;
		const name = cleanDisplayName(entry.name, 120);
		if (!name) continue;
		let url: string | null = null;
		if (entry.url !== undefined && entry.url !== null) {
			const checked = validateSupporterUrl(platform, entry.url);
			if (!checked.ok) continue;
			url = checked.url;
		}
		const key = `${platform}\u0000${name.toLowerCase()}\u0000${url ?? ''}`;
		if (seen.has(key)) continue;
		seen.add(key);
		supporters.push({ platform, name, url });
	}
	supporters.sort(compareSupporters);
	return { valid: true, supporters, updatedAt: raw.updated_at as string };
}

export function normalizeFundingData(
	configRaw: unknown,
	contributorsRaw: unknown,
	supportersRaw: unknown
): FundingData {
	const config = parseFundingConfig(configRaw);
	const contributors = parseContributors(contributorsRaw);
	const supporters = parseSupporters(supportersRaw);
	return {
		schemaVersion: FUNDING_SCHEMA_VERSION,
		channels: config.channels,
		contributors: contributors.contributors,
		supporters: supporters.supporters,
		configured: config.configured,
		configUpdatedAt: config.updatedAt,
		supportersUpdatedAt: supporters.updatedAt
	};
}

/** Loads the embedded public funding snapshots. Never performs network I/O. */
export function loadFundingData(): FundingData {
	return normalizeFundingData(rawConfig, rawContributors, rawSupporters);
}

const SUPPORT_BLOCKED_REASONS: readonly SupportBlockedReason[] = [
	'opted_out',
	'no_configured_channel',
	'snoozed',
	'playback_active',
	'party_running',
	'first_use_grace',
	'scheduled',
	'rolling_cap'
];

function nullableUnixSeconds(value: unknown): number | null | undefined {
	if (value === undefined || value === null) return null;
	if (typeof value !== 'number' || !Number.isFinite(value) || value < 0) return undefined;
	return Math.floor(value);
}

/** Defensively normalizes the support prompt state returned by the Tauri backend. */
export function normalizeSupportPromptState(raw: unknown): SupportPromptState | null {
	if (!isPlainObject(raw)) return null;
	const eligible = raw.eligible;
	const optOut = raw.opt_out;
	const configuredChannelPresent = raw.configured_channel_present;
	if (
		typeof eligible !== 'boolean' ||
		typeof optOut !== 'boolean' ||
		typeof configuredChannelPresent !== 'boolean'
	) {
		return null;
	}
	const snoozedUntil = nullableUnixSeconds(raw.snoozed_until_unix);
	const nextEligible = nullableUnixSeconds(raw.next_eligible_unix);
	if (snoozedUntil === undefined || nextEligible === undefined) return null;
	const reasonValue = raw.blocked_reason ?? null;
	if (
		reasonValue !== null &&
		(typeof reasonValue !== 'string' ||
			!SUPPORT_BLOCKED_REASONS.includes(reasonValue as SupportBlockedReason))
	) {
		return null;
	}
	return {
		eligible,
		opt_out: optOut,
		snoozed_until_unix: snoozedUntil,
		next_eligible_unix: nextEligible,
		blocked_reason: reasonValue as SupportBlockedReason | null,
		configured_channel_present: configuredChannelPresent
	};
}

/** True when the backend state allows presenting a reminder in the current local context. */
export function canDisplaySupportPrompt(
	state: SupportPromptState | null | undefined,
	options: { suppressed?: boolean } = {}
): boolean {
	if (!state || options.suppressed) return false;
	return (
		state.eligible &&
		!state.opt_out &&
		state.configured_channel_present &&
		state.blocked_reason === null
	);
}

/** Formats a Unix timestamp in seconds for discreet reminder/settings copy. */
export function formatSupportDate(seconds: number | null | undefined): string | null {
	if (typeof seconds !== 'number' || !Number.isFinite(seconds) || seconds <= 0) return null;
	const date = new Date(seconds * 1000);
	if (Number.isNaN(date.getTime())) return null;
	try {
		return new Intl.DateTimeFormat(undefined, { dateStyle: 'medium' }).format(date);
	} catch {
		return date.toLocaleDateString();
	}
}
