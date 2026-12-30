// Shared schema validation and normalization helpers for funding/support data (spec 025).
//
// Public JSON schemas (all versioned with schema_version = 1):
//
//   apps/master/src/lib/funding/config.json
//     {
//       "schema_version": 1,
//       "updated_at": optional ISO-8601 date or UTC timestamp,
//       "channels": [
//         {
//           "id": "github_sponsors" | "ko_fi" | "liberapay" | "open_collective" | "buy_me_a_coffee",
//           "enabled": boolean,
//           "username": string | null,
//           "url": string | null
//         }
//       ]
//     }
//     A channel is configured only when enabled=true and url is an allowlisted HTTPS URL.
//     Unconfigured channels keep username/url null and enabled=false.
//
//   apps/master/src/lib/funding/contributors.json
//     {
//       "schema_version": 1,
//       "contributors": [{ "name": string, "url"?: https URL, "role"?: string }]
//     }
//
//   apps/master/src/lib/funding/supporters.json
//     {
//       "schema_version": 1,
//       "updated_at": ISO-8601 UTC timestamp,
//       "supporters": [
//         {
//           "platform": "github_sponsors" | "liberapay" | "open_collective",
//           "name": string,
//           "url"?: https URL
//         }
//       ]
//     }
//
// Privacy rules: no emails, payment amounts, tiers, transaction ids, tokens, secrets or
// private sponsorship fields. Funding URLs must use HTTPS and an allowlisted provider host.
import fs from 'node:fs';
import path from 'node:path';

export const SCHEMA_VERSION = 1;
export const FUNDING_DIR = 'apps/master/src/lib/funding';
export const CONFIG_PATH = `${FUNDING_DIR}/config.json`;
export const CONTRIBUTORS_PATH = `${FUNDING_DIR}/contributors.json`;
export const SUPPORTERS_PATH = `${FUNDING_DIR}/supporters.json`;
export const FUNDING_YML_PATH = '.github/FUNDING.yml';

export const SUPPORTED_CHANNELS = [
	{
		id: 'github_sponsors',
		fundingKey: 'github',
		label: 'GitHub Sponsors',
		host: 'github.com',
		usernamePattern: /^[A-Za-z0-9](?:[A-Za-z0-9-]{0,37}[A-Za-z0-9])?$/
	},
	{
		id: 'ko_fi',
		fundingKey: 'ko_fi',
		label: 'Ko-fi',
		host: 'ko-fi.com',
		usernamePattern: /^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$/
	},
	{
		id: 'liberapay',
		fundingKey: 'liberapay',
		label: 'Liberapay',
		host: 'liberapay.com',
		usernamePattern: /^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$/
	},
	{
		id: 'open_collective',
		fundingKey: 'open_collective',
		label: 'Open Collective',
		host: 'opencollective.com',
		usernamePattern: /^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$/
	},
	{
		id: 'buy_me_a_coffee',
		fundingKey: 'buy_me_a_coffee',
		label: 'Buy Me a Coffee',
		host: 'buymeacoffee.com',
		usernamePattern: /^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$/
	}
];

export const CHANNEL_BY_ID = new Map(SUPPORTED_CHANNELS.map((channel) => [channel.id, channel]));
export const CHANNEL_BY_FUNDING_KEY = new Map(
	SUPPORTED_CHANNELS.map((channel) => [channel.fundingKey, channel])
);
export const SUPPORTER_PLATFORMS = ['github_sponsors', 'liberapay', 'open_collective'];

export const EMAIL_PATTERN = /[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}/;
const CONTROL_CHAR_PATTERN = /[\u0000-\u001f\u007f]/;
const CONTROL_CHAR_GLOBAL_PATTERN = /[\u0000-\u001f\u007f]/g;
const PLACEHOLDER_WORD_PATTERN =
	/(?:^|[^a-z0-9])(?:tbd|todo|fixme|replace[_-]?me|change[_-]?me|placeholder)(?:[^a-z0-9]|$)/i;
const PLACEHOLDER_IDENTIFIER_PATTERN =
	/^(?:username|user|handle|your[_-]?(?:username|handle|name|account|site|link)|yourname|your-name|replace[_-]?me|tbd|todo|placeholder)$/i;
const SENSITIVE_KEY_PATTERN =
	/(?:e-?mail|amount|tier|transaction|payment|payer|customer|private|secret|token|password|passwd|api[_-]?key|tax|invoice|receipt|iban|phone|address|card|cvv|credential)/i;

export const SECRET_PATTERNS = [
	{ label: 'GitHub token', pattern: /gh[pousr]_[A-Za-z0-9]{20,}/ },
	{ label: 'GitHub fine-grained token', pattern: /github_pat_[A-Za-z0-9_]{20,}/ },
	{ label: 'private key', pattern: /-----BEGIN (?:[A-Z0-9 ]+ )?PRIVATE KEY-----/ },
	{ label: 'AWS access key', pattern: /AKIA[0-9A-Z]{16}/ },
	{ label: 'Slack token', pattern: /xox[baprs]-[A-Za-z0-9-]{10,}/ },
	{ label: 'bearer token', pattern: /\bBearer\s+[A-Za-z0-9._~+/=-]{20,}/i }
];

export function isPlainObject(value) {
	return value !== null && typeof value === 'object' && !Array.isArray(value);
}

function addError(errors, location, message) {
	errors.push(`${location}: ${message}`);
}

export function hasPlaceholderText(value) {
	if (typeof value !== 'string') return false;
	const trimmed = value.trim();
	if (!trimmed) return true;
	if (/[<>]/.test(trimmed)) return true;
	if (PLACEHOLDER_WORD_PATTERN.test(trimmed)) return true;
	if (PLACEHOLDER_IDENTIFIER_PATTERN.test(trimmed)) return true;
	if (/your[-_ ]?(?:username|handle|name|account|site|link)/i.test(trimmed)) return true;
	return false;
}

export function hasPlaceholderUrl(value) {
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

export function cleanDisplayName(value, maxLength = 120) {
	if (typeof value !== 'string') return null;
	const cleaned = value
		.replace(CONTROL_CHAR_GLOBAL_PATTERN, ' ')
		.replace(/\s+/g, ' ')
		.trim();
	if (!cleaned || cleaned.length > maxLength) return null;
	if (EMAIL_PATTERN.test(cleaned)) return null;
	if (hasPlaceholderText(cleaned)) return null;
	for (const { pattern } of SECRET_PATTERNS) {
		if (pattern.test(cleaned)) return null;
	}
	return cleaned;
}

export function parseSafeHttpsUrl(raw) {
	if (typeof raw !== 'string') return { ok: false, errors: ['must be a string URL'] };
	if (!raw) return { ok: false, errors: ['must not be empty'] };
	if (raw !== raw.trim()) return { ok: false, errors: ['must not have surrounding whitespace'] };
	if (raw.length > 2048) return { ok: false, errors: ['is too long'] };
	if (CONTROL_CHAR_PATTERN.test(raw) || /\s/.test(raw) || raw.includes('\\')) {
		return { ok: false, errors: ['must not contain whitespace, control characters, or backslashes'] };
	}
	if (EMAIL_PATTERN.test(raw)) return { ok: false, errors: ['must not contain an email address'] };
	if (hasPlaceholderUrl(raw)) return { ok: false, errors: ['must not use a placeholder URL'] };
	if (raw.includes('?') || raw.includes('#')) {
		return { ok: false, errors: ['must not include query parameters or fragments'] };
	}

	let parsed;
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
	if (authority.includes(':') || parsed.port) return { ok: false, errors: ['must not specify a port'] };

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
	return { ok: true, url: parsed, errors: [] };
}

export function validateChannelUrl(channelId, raw) {
	const definition = CHANNEL_BY_ID.get(channelId);
	if (!definition) return { ok: false, errors: [`unknown channel id "${channelId}"`] };
	const safe = parseSafeHttpsUrl(raw);
	if (!safe.ok) return { ok: false, errors: safe.errors };
	const host = safe.url.hostname.toLowerCase();
	if (host !== definition.host) return { ok: false, errors: [`host must be ${definition.host}`] };
	const normalizedPath = safe.url.pathname.replace(/\/$/, '');
	let username;
	if (channelId === 'github_sponsors') {
		const match = /^\/sponsors\/([^/]+)$/.exec(normalizedPath);
		if (!match) return { ok: false, errors: ['path must be /sponsors/<username>'] };
		username = match[1];
	} else {
		const match = /^\/([^/]+)$/.exec(normalizedPath);
		if (!match) return { ok: false, errors: ['path must be /<username>'] };
		username = match[1];
	}
	if (!definition.usernamePattern.test(username)) {
		return { ok: false, errors: ['username has an invalid format'] };
	}
	if (hasPlaceholderText(username)) return { ok: false, errors: ['username must not be a placeholder'] };
	return {
		ok: true,
		url: `https://${definition.host}${normalizedPath}`,
		username,
		errors: []
	};
}

export function validateSupporterUrl(platform, raw) {
	if (!SUPPORTER_PLATFORMS.includes(platform)) {
		return { ok: false, errors: [`unsupported supporter platform "${platform}"`] };
	}
	const safe = parseSafeHttpsUrl(raw);
	if (!safe.ok) return { ok: false, errors: safe.errors };
	const host = safe.url.hostname.toLowerCase();
	const normalizedPath = safe.url.pathname.replace(/\/$/, '');

	if (platform === 'github_sponsors') {
		if (host !== 'github.com') return { ok: false, errors: ['host must be github.com'] };
		const match = /^(?:\/sponsors)?\/([^/]+)$/.exec(normalizedPath);
		if (!match) return { ok: false, errors: ['path must be /<username> or /sponsors/<username>'] };
		const definition = CHANNEL_BY_ID.get('github_sponsors');
		const username = match[1];
		if (!definition.usernamePattern.test(username)) {
			return { ok: false, errors: ['username has an invalid format'] };
		}
		if (hasPlaceholderText(username)) return { ok: false, errors: ['username must not be a placeholder'] };
		return { ok: true, url: `https://github.com/${username}`, username, errors: [] };
	}

	if (platform === 'liberapay') {
		if (host !== 'liberapay.com') return { ok: false, errors: ['host must be liberapay.com'] };
		const match = /^\/([^/]+)$/.exec(normalizedPath);
		if (!match) return { ok: false, errors: ['path must be /<username>'] };
		const definition = CHANNEL_BY_ID.get('liberapay');
		const username = match[1];
		if (!definition.usernamePattern.test(username)) {
			return { ok: false, errors: ['username has an invalid format'] };
		}
		if (hasPlaceholderText(username)) return { ok: false, errors: ['username must not be a placeholder'] };
		return { ok: true, url: `https://liberapay.com/${username}`, username, errors: [] };
	}

	if (platform === 'open_collective') {
		if (host !== 'opencollective.com') return { ok: false, errors: ['host must be opencollective.com'] };
		const match = /^\/([^/]+)$/.exec(normalizedPath);
		if (!match) return { ok: false, errors: ['path must be /<slug>'] };
		const definition = CHANNEL_BY_ID.get('open_collective');
		const slug = match[1];
		if (!definition.usernamePattern.test(slug)) {
			return { ok: false, errors: ['slug has an invalid format'] };
		}
		if (hasPlaceholderText(slug)) return { ok: false, errors: ['slug must not be a placeholder'] };
		return {
			ok: true,
			url: `https://opencollective.com/${slug}`,
			username: slug,
			errors: []
		};
	}

	return { ok: false, errors: ['unsupported supporter platform'] };
}

export function validatePublicProfileUrl(raw) {
	const safe = parseSafeHttpsUrl(raw);
	if (!safe.ok) return { ok: false, errors: safe.errors };
	return { ok: true, url: safe.url.href.replace(/\/$/, ''), errors: [] };
}

export function scanStringForPrivacy(value, location, errors) {
	if (typeof value !== 'string') return;
	if (EMAIL_PATTERN.test(value)) addError(errors, location, 'must not contain an email address');
	for (const { label, pattern } of SECRET_PATTERNS) {
		if (pattern.test(value)) {
			addError(errors, location, `must not contain a secret-like value (${label})`);
		}
	}
}

export function scanJsonForPrivacy(value, location, errors) {
	if (Array.isArray(value)) {
		value.forEach((item, index) => scanJsonForPrivacy(item, `${location}[${index}]`, errors));
		return;
	}
	if (isPlainObject(value)) {
		for (const [key, child] of Object.entries(value)) {
			const childLocation = `${location}.${key}`;
			if (SENSITIVE_KEY_PATTERN.test(key)) {
				addError(errors, childLocation, 'sensitive/private field is not allowed');
			}
			scanJsonForPrivacy(child, childLocation, errors);
		}
		return;
	}
	scanStringForPrivacy(value, location, errors);
}

export function scanTextForSecrets(text, location, errors) {
	if (typeof text !== 'string') return;
	for (const { label, pattern } of SECRET_PATTERNS) {
		if (pattern.test(text)) addError(errors, location, `contains a secret-like value (${label})`);
	}
}

function validateAllowedKeys(object, allowedKeys, location, errors) {
	for (const key of Object.keys(object)) {
		if (!allowedKeys.includes(key)) addError(errors, `${location}.${key}`, 'unknown field');
	}
}

function validateSchemaVersion(value, location, errors) {
	if (value !== SCHEMA_VERSION) addError(errors, location, `schema_version must be ${SCHEMA_VERSION}`);
}

export function isValidIsoTimestamp(value, { allowDateOnly = true } = {}) {
	if (typeof value !== 'string') return false;
	if (allowDateOnly && /^\d{4}-\d{2}-\d{2}$/.test(value)) {
		const [year, month, day] = value.split('-').map(Number);
		const date = new Date(Date.UTC(year, month - 1, day));
		return (
			date.getUTCFullYear() === year &&
			date.getUTCMonth() === month - 1 &&
			date.getUTCDate() === day
		);
	}
	const pattern = allowDateOnly
		? /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d{1,3})?Z$/
		: /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d{1,3})?Z$/;
	if (!pattern.test(value)) return false;
	return !Number.isNaN(Date.parse(value));
}

function validateTimestamp(value, location, errors, { required = false, allowDateOnly = true } = {}) {
	if (value === undefined || value === null) {
		if (required) addError(errors, location, 'is required');
		return;
	}
	if (!isValidIsoTimestamp(value, { allowDateOnly })) {
		addError(errors, location, 'must be an ISO-8601 UTC timestamp or date');
	}
}

function readOptionalString(value, location, errors) {
	if (value === undefined || value === null) return null;
	if (typeof value !== 'string') {
		addError(errors, location, 'must be a string or null');
		return null;
	}
	if (value.trim() === '') return null;
	if (value !== value.trim()) {
		addError(errors, location, 'must not have surrounding whitespace');
		return value.trim();
	}
	return value;
}

export function validateConfigData(data) {
	const errors = [];
	const configuredChannels = new Map();
	let declaredChannels = 0;
	if (!isPlainObject(data)) {
		return {
			errors: ['config.json: root must be a JSON object'],
			configuredChannels,
			declaredChannels
		};
	}
	validateAllowedKeys(data, ['schema_version', 'updated_at', 'channels'], 'config.json', errors);
	validateSchemaVersion(data.schema_version, 'config.json.schema_version', errors);
	validateTimestamp(data.updated_at, 'config.json.updated_at', errors, { required: false });
	if (!Array.isArray(data.channels)) {
		addError(errors, 'config.json.channels', 'must be an array');
	} else {
		const seenIds = new Set();
		data.channels.forEach((entry, index) => {
			const location = `config.json.channels[${index}]`;
			if (!isPlainObject(entry)) {
				addError(errors, location, 'must be an object');
				return;
			}
			declaredChannels += 1;
			validateAllowedKeys(entry, ['id', 'enabled', 'username', 'url'], location, errors);
			const channelId = entry.id;
			if (typeof channelId !== 'string' || !CHANNEL_BY_ID.has(channelId)) {
				addError(
					errors,
					`${location}.id`,
					`must be one of ${SUPPORTED_CHANNELS.map((channel) => channel.id).join(', ')}`
				);
				return;
			}
			if (seenIds.has(channelId)) addError(errors, `${location}.id`, `duplicate channel id "${channelId}"`);
			seenIds.add(channelId);
			if (typeof entry.enabled !== 'boolean') {
				addError(errors, `${location}.enabled`, 'must be a boolean');
				return;
			}
			const username = readOptionalString(entry.username, `${location}.username`, errors);
			const url = readOptionalString(entry.url, `${location}.url`, errors);
			if (!entry.enabled) {
				if (username !== null || url !== null) {
					addError(errors, location, 'disabled channel must leave username and url null/absent');
				}
				return;
			}
			if (url === null) {
				addError(errors, `${location}.url`, 'enabled channel requires an allowlisted HTTPS URL');
				return;
			}
			const urlResult = validateChannelUrl(channelId, url);
			if (!urlResult.ok) {
				for (const error of urlResult.errors) addError(errors, `${location}.url`, error);
				return;
			}
			const definition = CHANNEL_BY_ID.get(channelId);
			let effectiveUsername = urlResult.username;
			if (username !== null) {
				if (!definition.usernamePattern.test(username)) {
					addError(errors, `${location}.username`, 'username has an invalid format');
					return;
				}
				if (hasPlaceholderText(username)) {
					addError(errors, `${location}.username`, 'username must not be a placeholder');
					return;
				}
				if (username.toLowerCase() !== urlResult.username.toLowerCase()) {
					addError(errors, `${location}.username`, 'username must match the URL path');
					return;
				}
				effectiveUsername = username;
			}
			configuredChannels.set(channelId, { username: effectiveUsername, url: urlResult.url });
		});
	}
	scanJsonForPrivacy(data, 'config.json', errors);
	return { errors, configuredChannels, declaredChannels };
}

export function validateContributorsData(data) {
	const errors = [];
	let contributorCount = 0;
	if (!isPlainObject(data)) {
		return { errors: ['contributors.json: root must be a JSON object'], contributorCount };
	}
	validateAllowedKeys(data, ['schema_version', 'contributors'], 'contributors.json', errors);
	validateSchemaVersion(data.schema_version, 'contributors.json.schema_version', errors);
	if (!Array.isArray(data.contributors)) {
		addError(errors, 'contributors.json.contributors', 'must be an array');
	} else {
		data.contributors.forEach((entry, index) => {
			contributorCount += 1;
			const location = `contributors.json.contributors[${index}]`;
			if (!isPlainObject(entry)) {
				addError(errors, location, 'must be an object');
				return;
			}
			validateAllowedKeys(entry, ['name', 'url', 'role'], location, errors);
			if (typeof entry.name !== 'string' || !entry.name.trim()) {
				addError(errors, `${location}.name`, 'must be a non-empty string');
			} else {
				const name = entry.name.trim();
				if (name.length > 120) addError(errors, `${location}.name`, 'must be at most 120 characters');
				if (CONTROL_CHAR_PATTERN.test(name)) addError(errors, `${location}.name`, 'must not contain control characters');
				if (hasPlaceholderText(name)) addError(errors, `${location}.name`, 'must not be a placeholder');
			}
			if (entry.role !== undefined && entry.role !== null) {
				if (typeof entry.role !== 'string' || !entry.role.trim()) {
					addError(errors, `${location}.role`, 'must be a non-empty string when present');
				} else {
					const role = entry.role.trim();
					if (role.length > 80) addError(errors, `${location}.role`, 'must be at most 80 characters');
					if (CONTROL_CHAR_PATTERN.test(role)) addError(errors, `${location}.role`, 'must not contain control characters');
					if (hasPlaceholderText(role)) addError(errors, `${location}.role`, 'must not be a placeholder');
				}
			}
			if (entry.url !== undefined && entry.url !== null) {
				const urlResult = validatePublicProfileUrl(entry.url);
				if (!urlResult.ok) {
					for (const error of urlResult.errors) addError(errors, `${location}.url`, error);
				}
			}
		});
	}
	scanJsonForPrivacy(data, 'contributors.json', errors);
	return { errors, contributorCount };
}

export function validateSupportersData(data) {
	const errors = [];
	let supporterCount = 0;
	if (!isPlainObject(data)) {
		return { errors: ['supporters.json: root must be a JSON object'], supporterCount };
	}
	validateAllowedKeys(data, ['schema_version', 'updated_at', 'supporters'], 'supporters.json', errors);
	validateSchemaVersion(data.schema_version, 'supporters.json.schema_version', errors);
	validateTimestamp(data.updated_at, 'supporters.json.updated_at', errors, { required: true });
	if (!Array.isArray(data.supporters)) {
		addError(errors, 'supporters.json.supporters', 'must be an array');
	} else {
		data.supporters.forEach((entry, index) => {
			supporterCount += 1;
			const location = `supporters.json.supporters[${index}]`;
			if (!isPlainObject(entry)) {
				addError(errors, location, 'must be an object');
				return;
			}
			validateAllowedKeys(entry, ['platform', 'name', 'url'], location, errors);
			const platform = entry.platform;
			const platformValid = typeof platform === 'string' && SUPPORTER_PLATFORMS.includes(platform);
			if (!platformValid) {
				addError(errors, `${location}.platform`, `must be one of ${SUPPORTER_PLATFORMS.join(', ')}`);
			}
			if (typeof entry.name !== 'string' || !entry.name.trim()) {
				addError(errors, `${location}.name`, 'must be a non-empty string');
			} else {
				const name = entry.name.trim();
				if (name.length > 120) addError(errors, `${location}.name`, 'must be at most 120 characters');
				if (CONTROL_CHAR_PATTERN.test(name)) addError(errors, `${location}.name`, 'must not contain control characters');
				if (hasPlaceholderText(name)) addError(errors, `${location}.name`, 'must not be a placeholder');
			}
			if (entry.url !== undefined && entry.url !== null && platformValid) {
				const urlResult = validateSupporterUrl(platform, entry.url);
				if (!urlResult.ok) {
					for (const error of urlResult.errors) addError(errors, `${location}.url`, error);
				}
			}
		});
	}
	scanJsonForPrivacy(data, 'supporters.json', errors);
	return { errors, supporterCount };
}

function compareText(left, right) {
	return left < right ? -1 : left > right ? 1 : 0;
}

export function compareSupporters(left, right) {
	return (
		compareText(left.platform, right.platform) ||
		compareText(left.name.toLowerCase(), right.name.toLowerCase()) ||
		compareText(left.name, right.name) ||
		compareText(left.url ?? '', right.url ?? '')
	);
}

export function normalizeSupporters(entries) {
	if (!Array.isArray(entries)) return [];
	const normalized = [];
	const seen = new Set();
	for (const raw of entries) {
		if (!isPlainObject(raw)) continue;
		if (typeof raw.platform !== 'string' || !SUPPORTER_PLATFORMS.includes(raw.platform)) continue;
		const name = cleanDisplayName(raw.name);
		if (!name) continue;
		const entry = { platform: raw.platform, name };
		if (raw.url !== undefined && raw.url !== null) {
			const checked = validateSupporterUrl(raw.platform, raw.url);
			if (checked.ok) entry.url = checked.url;
		}
		const key = `${entry.platform}\u0000${entry.name.toLowerCase()}\u0000${entry.url ?? ''}`;
		if (seen.has(key)) continue;
		seen.add(key);
		normalized.push(entry);
	}
	return normalized.sort(compareSupporters);
}

function stripYamlComment(raw) {
	let quote = null;
	let result = '';
	for (let index = 0; index < raw.length; index += 1) {
		const char = raw[index];
		if (quote) {
			result += char;
			if (char === quote) {
				if (quote === "'" && raw[index + 1] === "'") {
					result += raw[index + 1];
					index += 1;
				} else if (!(quote === '"' && raw[index - 1] === '\\')) {
					quote = null;
				}
			}
			continue;
		}
		if (char === "'" || char === '"') {
			quote = char;
			result += char;
			continue;
		}
		if (char === '#' && (index === 0 || /\s/.test(raw[index - 1]))) break;
		result += char;
	}
	return result.trim();
}

function parseYamlScalar(raw) {
	const trimmed = raw.trim();
	if (!trimmed) return { value: '' };
	const first = trimmed[0];
	if (first === "'" || first === '"') {
		if (trimmed.length < 2 || trimmed[trimmed.length - 1] !== first) {
			return { error: 'unterminated quoted YAML string' };
		}
		let inner = trimmed.slice(1, -1);
		if (first === '"') {
			inner = inner.replace(/\\"/g, '"').replace(/\\\\/g, '\\');
		} else {
			inner = inner.replace(/''/g, "'");
		}
		return { value: inner };
	}
	if (trimmed.startsWith('[') || trimmed.startsWith('{')) {
		return { error: 'unsupported inline YAML structure' };
	}
	return { value: trimmed };
}

function splitInlineList(inner) {
	const items = [];
	let current = '';
	let quote = null;
	for (let index = 0; index < inner.length; index += 1) {
		const char = inner[index];
		if (quote) {
			current += char;
			if (char === quote) {
				if (quote === "'" && inner[index + 1] === "'") {
					current += inner[index + 1];
					index += 1;
				} else if (!(quote === '"' && inner[index - 1] === '\\')) {
					quote = null;
				}
			}
			continue;
		}
		if (char === "'" || char === '"') {
			quote = char;
			current += char;
			continue;
		}
		if (char === ',') {
			items.push(current);
			current = '';
			continue;
		}
		if (char === '[' || char === ']' || char === '{' || char === '}') return null;
		current += char;
	}
	if (quote) return null;
	items.push(current);
	return items;
}

function parseYamlValue(raw) {
	const trimmed = raw.trim();
	if (trimmed.startsWith('[')) {
		if (!trimmed.endsWith(']')) return { error: 'unterminated inline YAML list' };
		const inner = trimmed.slice(1, -1).trim();
		if (!inner) return { value: [] };
		const parts = splitInlineList(inner);
		if (!parts) return { error: 'malformed inline YAML list' };
		const values = [];
		for (const part of parts) {
			const parsed = parseYamlScalar(part);
			if (parsed.error) return parsed;
			if (!String(parsed.value).trim()) return { error: 'inline YAML list contains an empty value' };
			values.push(parsed.value);
		}
		return { value: values };
	}
	return parseYamlScalar(trimmed);
}

export function parseFundingYaml(text) {
	const errors = [];
	const configured = new Map();
	if (typeof text !== 'string') {
		return { errors: ['.github/FUNDING.yml: content must be text'], configured };
	}
	const seenKeys = new Set();
	text.split(/\r?\n/).forEach((rawLine, index) => {
		const lineNumber = index + 1;
		const location = `.github/FUNDING.yml:${lineNumber}`;
		const trimmedLine = rawLine.trim();
		if (!trimmedLine || trimmedLine.startsWith('#')) return;
		if (/^\s/.test(rawLine)) {
			addError(errors, location, 'unexpected indentation (FUNDING.yml must be a flat mapping)');
			return;
		}
		if (trimmedLine.startsWith('-') || trimmedLine.startsWith('[')) {
			addError(errors, location, 'unexpected YAML sequence');
			return;
		}
		const match = /^([A-Za-z_][A-Za-z0-9_]*)\s*:\s*(.*)$/.exec(trimmedLine);
		if (!match) {
			addError(errors, location, 'unsupported YAML syntax');
			return;
		}
		const key = match[1];
		const rawValue = match[2];
		if (!CHANNEL_BY_FUNDING_KEY.has(key)) {
			if (key === 'custom') {
				addError(
					errors,
					`${location}:${key}`,
					'"custom" funding entries are not supported by the app config; keep it commented out'
				);
			} else {
				addError(errors, `${location}:${key}`, `unsupported funding key "${key}"`);
			}
			return;
		}
		if (seenKeys.has(key)) {
			addError(errors, `${location}:${key}`, `duplicate key "${key}"`);
			return;
		}
		seenKeys.add(key);
		const value = stripYamlComment(rawValue).trim();
		if (!value || /^(?:null|~)$/i.test(value)) return;
		const parsed = parseYamlValue(value);
		if (parsed.error) {
			addError(errors, `${location}:${key}`, parsed.error);
			return;
		}
		const values = Array.isArray(parsed.value) ? parsed.value : [parsed.value];
		if (values.length === 0) return;
		if (values.length > 1) {
			addError(
				errors,
				`${location}:${key}`,
				`"${key}" must contain a single username; the app config supports one account per platform`
			);
			return;
		}
		const rawUsername = values[0];
		if (typeof rawUsername !== 'string') {
			addError(errors, `${location}:${key}`, 'username must be a string');
			return;
		}
		const username = rawUsername.trim();
		if (!username) return;
		if (/^https?:\/\//i.test(username) || username.includes('/') || username.includes('@')) {
			addError(errors, `${location}:${key}`, `"${key}" must be a username, not a URL or email`);
			return;
		}
		if (hasPlaceholderText(username)) {
			addError(errors, `${location}:${key}`, `"${key}" uses a placeholder username`);
			return;
		}
		const definition = CHANNEL_BY_FUNDING_KEY.get(key);
		if (!definition.usernamePattern.test(username)) {
			addError(errors, `${location}:${key}`, `"${key}" has an invalid username format`);
			return;
		}
		configured.set(key, { channelId: definition.id, username });
	});
	return { errors, configured };
}

export function validateFundingParity(configuredChannels, fundingYamlText) {
	const parsed = parseFundingYaml(fundingYamlText);
	const errors = [...parsed.errors];
	for (const [fundingKey, entry] of parsed.configured) {
		const definition = CHANNEL_BY_FUNDING_KEY.get(fundingKey);
		if (!definition) continue;
		const configEntry = configuredChannels.get(definition.id);
		if (!configEntry) {
			addError(
				errors,
				`.github/FUNDING.yml:${fundingKey}`,
				`is configured as "${entry.username}" but ${CONFIG_PATH} does not enable ${definition.id}`
			);
		} else if (configEntry.username.toLowerCase() !== entry.username.toLowerCase()) {
			addError(
				errors,
				`.github/FUNDING.yml:${fundingKey}`,
				`username "${entry.username}" does not match ${CONFIG_PATH} ${definition.id} username "${configEntry.username}"`
			);
		}
	}
	for (const [channelId, configEntry] of configuredChannels) {
		const definition = CHANNEL_BY_ID.get(channelId);
		if (!definition) continue;
		if (!parsed.configured.has(definition.fundingKey)) {
			addError(
				errors,
				`${CONFIG_PATH}:${channelId}`,
				`is configured as "${configEntry.username}" but .github/FUNDING.yml has no matching "${definition.fundingKey}" entry`
			);
		}
	}
	return { errors, parsed, configuredChannels };
}

export function collectFundingErrors(root) {
	const errors = [];
	const summary = {
		declaredChannels: 0,
		configuredChannels: 0,
		contributors: 0,
		supporters: 0
	};
	const files = [
		{ label: 'config.json', rel: CONFIG_PATH },
		{ label: 'contributors.json', rel: CONTRIBUTORS_PATH },
		{ label: 'supporters.json', rel: SUPPORTERS_PATH },
		{ label: 'FUNDING.yml', rel: FUNDING_YML_PATH }
	];
	const texts = new Map();
	for (const { label, rel } of files) {
		try {
			const text = fs.readFileSync(path.join(root, rel), 'utf8');
			texts.set(label, text);
			scanTextForSecrets(text, rel, errors);
		} catch {
			addError(errors, rel, 'missing or unreadable file');
		}
	}

	let configResult = {
		errors: [],
		configuredChannels: new Map(),
		declaredChannels: 0
	};
	if (texts.has('config.json')) {
		let data;
		try {
			data = JSON.parse(texts.get('config.json'));
		} catch {
			addError(errors, CONFIG_PATH, 'invalid JSON');
		}
		if (data !== undefined) {
			configResult = validateConfigData(data);
			errors.push(...configResult.errors);
		}
	}
	summary.declaredChannels = configResult.declaredChannels;
	summary.configuredChannels = configResult.configuredChannels.size;

	if (texts.has('contributors.json')) {
		let data;
		try {
			data = JSON.parse(texts.get('contributors.json'));
		} catch {
			addError(errors, CONTRIBUTORS_PATH, 'invalid JSON');
		}
		if (data !== undefined) {
			const result = validateContributorsData(data);
			errors.push(...result.errors);
			summary.contributors = result.contributorCount;
		}
	}

	if (texts.has('supporters.json')) {
		let data;
		try {
			data = JSON.parse(texts.get('supporters.json'));
		} catch {
			addError(errors, SUPPORTERS_PATH, 'invalid JSON');
		}
		if (data !== undefined) {
			const result = validateSupportersData(data);
			errors.push(...result.errors);
			summary.supporters = result.supporterCount;
		}
	}

	if (texts.has('FUNDING.yml')) {
		const parity = validateFundingParity(configResult.configuredChannels, texts.get('FUNDING.yml'));
		errors.push(...parity.errors);
	}

	const workflowPath = path.join(root, '.github/workflows/funding-supporters.yml');
	if (fs.existsSync(workflowPath)) {
		scanTextForSecrets(
			fs.readFileSync(workflowPath, 'utf8'),
			'.github/workflows/funding-supporters.yml',
			errors
		);
	}

	return { errors, summary };
}
