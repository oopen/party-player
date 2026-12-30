#!/usr/bin/env node
// Refresh the tracked public supporters snapshot (spec 025) from public, opt-in sources.
//
// Sources:
//   - GitHub Sponsors GraphQL (active public sponsorships only) using FUNDING_SPONSORS_TOKEN
//     from the environment; the token is never accepted on the command line or logged.
//   - Liberapay public JSON: /{username}/public.json and /{username}/patrons/public.json.
//   - Open Collective public GraphQL (only when the channel is configured).
//   - Ko-fi and Buy Me a Coffee are link-only and are never polled.
//
// Failures and malformed responses retain the last-known-good entries for that platform.
// Output is normalized, deduplicated, deterministically sorted and written atomically only
// when meaningful content changes (updated_at changes only with content).
//
// Usage:
//   node scripts/update-supporters.mjs [--dry-run | --check]
import { randomUUID } from 'node:crypto';
import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import {
	CONFIG_PATH,
	SCHEMA_VERSION,
	SECRET_PATTERNS,
	SUPPORTER_PLATFORMS,
	SUPPORTERS_PATH,
	cleanDisplayName,
	hasPlaceholderText,
	isPlainObject,
	normalizeSupporters,
	validateConfigData,
	validateSupportersData,
	validateSupporterUrl
} from './funding-lib.mjs';

const DEFAULT_ROOT = path.resolve(import.meta.dirname, '..');

export const GITHUB_GRAPHQL_ENDPOINT = 'https://api.github.com/graphql';
export const LIBERAPAY_BASE_URL = 'https://liberapay.com';
export const OPEN_COLLECTIVE_GRAPHQL_ENDPOINT = 'https://api.opencollective.com/graphql/v2';
export const DEFAULT_TIMEOUT_MS = 15_000;
export const MAX_GITHUB_PAGES = 10;
export const MAX_OPEN_COLLECTIVE_PAGES = 10;
const GITHUB_PAGE_SIZE = 100;
const OPEN_COLLECTIVE_PAGE_SIZE = 100;
const GITHUB_USERNAME_PATTERN = /^[A-Za-z0-9](?:[A-Za-z0-9-]{0,37}[A-Za-z0-9])?$/;
const LIBERAPAY_USERNAME_PATTERN = /^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$/;
const OPEN_COLLECTIVE_SLUG_PATTERN = /^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$/;

function globalPattern(pattern) {
	return new RegExp(pattern.source, pattern.flags.includes('g') ? pattern.flags : `${pattern.flags}g`);
}

export function redactSecrets(text, secrets = []) {
	let result = String(text ?? '');
	for (const secret of secrets) {
		if (typeof secret !== 'string' || secret.length === 0) continue;
		result = result.split(secret).join('[redacted]');
	}
	for (const { pattern } of SECRET_PATTERNS) {
		result = result.replace(globalPattern(pattern), '[redacted]');
	}
	return result;
}

export function sanitizeErrorMessage(error, secrets = []) {
	const base = error instanceof Error ? error.message : String(error);
	return redactSecrets(base, secrets)
		.replace(/[\r\n]+/g, ' ')
		.trim()
		.slice(0, 300);
}

async function fetchJson({
	fetchImpl,
	url,
	init,
	label,
	secrets = [],
	timeoutMs = DEFAULT_TIMEOUT_MS
}) {
	if (typeof fetchImpl !== 'function') throw new Error(`${label}: fetch is unavailable`);
	let response;
	try {
		response = await fetchImpl(url, { ...init, signal: AbortSignal.timeout(timeoutMs) });
	} catch (error) {
		throw new Error(`${label}: request failed (${sanitizeErrorMessage(error, secrets)})`);
	}
	if (!response || typeof response !== 'object' || typeof response.ok !== 'boolean') {
		throw new Error(`${label}: invalid response`);
	}
	if (!response.ok) throw new Error(`${label}: HTTP ${response.status ?? 'error'}`);
	let text;
	try {
		if (typeof response.text === 'function') {
			text = await response.text();
		} else if (typeof response.json === 'function') {
			return await response.json();
		} else {
			throw new Error('missing body reader');
		}
	} catch {
		throw new Error(`${label}: unreadable response`);
	}
	try {
		return JSON.parse(text);
	} catch {
		throw new Error(`${label}: malformed JSON response`);
	}
}

function firstNonEmptyString(...values) {
	for (const value of values) {
		if (typeof value === 'string' && value.trim()) return value;
	}
	return null;
}

function createSupporter(platform, name, url) {
	const safeName = cleanDisplayName(name);
	if (!safeName) return null;
	const entry = { platform, name: safeName };
	if (url) {
		const checked = validateSupporterUrl(platform, url);
		if (!checked.ok) return null;
		entry.url = checked.url;
	}
	return entry;
}

function githubSponsorsQuery(ownerType) {
	return `query PartyPlayerPublicSponsors($login: String!, $cursor: String) {
  ${ownerType}(login: $login) {
    sponsorshipsAsMaintainer(first: ${GITHUB_PAGE_SIZE}, after: $cursor, includePrivate: false, activeOnly: true) {
      pageInfo {
        hasNextPage
        endCursor
      }
      nodes {
        isActive
        privacyLevel
        sponsorEntity {
          __typename
          ... on User {
            login
            name
            url
          }
          ... on Organization {
            login
            name
            url
          }
        }
      }
    }
  }
}`;
}

function parseGithubPage(data, ownerType) {
	if (!isPlainObject(data)) throw new Error('malformed GraphQL response');
	if (Array.isArray(data.errors) && data.errors.length > 0) {
		const onlyNotFound = data.errors.every(
			(error) =>
				isPlainObject(error) &&
				typeof error.message === 'string' &&
				/could not resolve to a/i.test(error.message)
		);
		const owner = isPlainObject(data.data) ? data.data[ownerType] : null;
		if (onlyNotFound && !isPlainObject(owner)) {
			return { notFound: true, supporters: [], hasNextPage: false, endCursor: null };
		}
		throw new Error(`GraphQL request failed (${data.errors.length} error(s))`);
	}
	const owner = isPlainObject(data.data) ? data.data[ownerType] : null;
	if (!isPlainObject(owner)) {
		return { notFound: true, supporters: [], hasNextPage: false, endCursor: null };
	}
	const connection = owner.sponsorshipsAsMaintainer;
	if (!isPlainObject(connection) || !Array.isArray(connection.nodes)) {
		throw new Error('malformed sponsorships connection');
	}
	const pageInfo = isPlainObject(connection.pageInfo) ? connection.pageInfo : {};
	const hasNextPage = pageInfo.hasNextPage === true;
	const endCursor = typeof pageInfo.endCursor === 'string' && pageInfo.endCursor ? pageInfo.endCursor : null;
	if (hasNextPage && !endCursor) throw new Error('pagination cursor missing');

	const supporters = [];
	let malformed = 0;
	for (const node of connection.nodes) {
		if (!isPlainObject(node)) {
			malformed += 1;
			continue;
		}
		if (node.isActive === false) continue;
		const privacy = typeof node.privacyLevel === 'string' ? node.privacyLevel.toUpperCase() : null;
		if (node.isPrivate === true || node.private === true || (privacy !== null && privacy !== 'PUBLIC')) {
			continue;
		}
		const entity = node.sponsorEntity;
		if (!isPlainObject(entity)) {
			malformed += 1;
			continue;
		}
		const login = typeof entity.login === 'string' ? entity.login.trim() : '';
		if (!GITHUB_USERNAME_PATTERN.test(login)) {
			malformed += 1;
			continue;
		}
		const displayName = cleanDisplayName(entity.name) ?? cleanDisplayName(login);
		if (!displayName) {
			malformed += 1;
			continue;
		}
		const supporter = createSupporter('github_sponsors', displayName, `https://github.com/${login}`);
		if (!supporter) {
			malformed += 1;
			continue;
		}
		supporters.push(supporter);
	}
	if (connection.nodes.length > 0 && supporters.length === 0 && malformed > 0) {
		throw new Error('malformed sponsorship entries');
	}
	return { notFound: false, supporters, hasNextPage, endCursor };
}

async function fetchGithubPage({ ownerType, username, cursor, token, fetchImpl, timeoutMs }) {
	const data = await fetchJson({
		fetchImpl,
		url: GITHUB_GRAPHQL_ENDPOINT,
		init: {
			method: 'POST',
			headers: {
				Accept: 'application/json',
				Authorization: `Bearer ${token}`,
				'Content-Type': 'application/json',
				'User-Agent': 'party-player-funding-updater'
			},
			body: JSON.stringify({
				query: githubSponsorsQuery(ownerType),
				variables: { login: username, cursor }
			})
		},
		label: 'GitHub Sponsors',
		secrets: [token],
		timeoutMs
	});
	try {
		return parseGithubPage(data, ownerType);
	} catch (error) {
		throw new Error(`GitHub Sponsors: ${sanitizeErrorMessage(error, [token])}`);
	}
}

async function listGithubSponsorshipsForOwner(ownerType, username, options) {
	const { token, fetchImpl, timeoutMs, maxPages } = options;
	const supporters = [];
	let cursor = null;
	for (let page = 0; page < maxPages; page += 1) {
		const result = await fetchGithubPage({ ownerType, username, cursor, token, fetchImpl, timeoutMs });
		if (result.notFound) return { notFound: true, supporters: [] };
		supporters.push(...result.supporters);
		if (!result.hasNextPage) return { notFound: false, supporters };
		if (!result.endCursor || result.endCursor === cursor) {
			throw new Error('GitHub Sponsors: pagination cursor did not advance');
		}
		cursor = result.endCursor;
	}
	throw new Error('GitHub Sponsors: pagination limit reached');
}

export async function fetchGitHubSponsors({
	username,
	token,
	fetchImpl = globalThis.fetch,
	timeoutMs = DEFAULT_TIMEOUT_MS,
	maxPages = MAX_GITHUB_PAGES
} = {}) {
	if (!username) return { skipped: true, reason: 'unconfigured', supporters: [] };
	if (!token) return { skipped: true, reason: 'missing_token', supporters: [] };
	if (!GITHUB_USERNAME_PATTERN.test(username) || hasPlaceholderText(username)) {
		throw new Error('GitHub Sponsors: configured username is invalid');
	}
	const options = { token, fetchImpl, timeoutMs, maxPages };
	let result = await listGithubSponsorshipsForOwner('user', username, options);
	if (result.notFound) result = await listGithubSponsorshipsForOwner('organization', username, options);
	if (result.notFound) throw new Error('GitHub Sponsors: configured account was not found');
	return { skipped: false, supporters: result.supporters };
}

export async function fetchLiberapaySupporters({
	username,
	fetchImpl = globalThis.fetch,
	timeoutMs = DEFAULT_TIMEOUT_MS,
	baseUrl = LIBERAPAY_BASE_URL
} = {}) {
	if (!username) return { skipped: true, reason: 'unconfigured', supporters: [] };
	if (!LIBERAPAY_USERNAME_PATTERN.test(username) || hasPlaceholderText(username)) {
		throw new Error('Liberapay: configured username is invalid');
	}
	if (typeof baseUrl !== 'string' || !baseUrl.startsWith('https://')) {
		throw new Error('Liberapay: base URL must use HTTPS');
	}
	const base = baseUrl.replace(/\/+$/, '');
	if (!/^https:\/\/[^/?#]+\.[^/?#]+/i.test(base)) {
		throw new Error('Liberapay: base URL must use HTTPS with a public host');
	}
	const encoded = encodeURIComponent(username);
	const requestInit = {
		method: 'GET',
		headers: {
			Accept: 'application/json',
			'User-Agent': 'party-player-funding-updater'
		}
	};
	const publicData = await fetchJson({
		fetchImpl,
		url: `${base}/${encoded}/public.json`,
		init: requestInit,
		label: 'Liberapay public profile',
		timeoutMs
	});
	if (!isPlainObject(publicData)) {
		throw new Error('Liberapay public profile: malformed response');
	}
	const publicUsername = typeof publicData.username === 'string' ? publicData.username.trim() : '';
	if (publicUsername && publicUsername.toLowerCase() !== username.toLowerCase()) {
		throw new Error('Liberapay public profile: username mismatch');
	}
	const patronsData = await fetchJson({
		fetchImpl,
		url: `${base}/${encoded}/patrons/public.json`,
		init: requestInit,
		label: 'Liberapay patrons',
		timeoutMs
	});
	let items;
	if (Array.isArray(patronsData)) {
		items = patronsData;
	} else if (isPlainObject(patronsData)) {
		items = [
			patronsData.patrons,
			patronsData.items,
			patronsData.results,
			patronsData.data,
			patronsData.supporters
		].find(Array.isArray);
		if (!items) throw new Error('Liberapay patrons: malformed response');
	} else {
		throw new Error('Liberapay patrons: malformed response');
	}

	const supporters = [];
	let malformed = 0;
	for (const item of items) {
		let rawUsername = null;
		let rawName = null;
		if (typeof item === 'string') {
			rawUsername = item;
			rawName = item;
		} else if (isPlainObject(item)) {
			rawUsername = firstNonEmptyString(item.username, item.login, item.handle);
			rawName = firstNonEmptyString(item.display_name, item.public_name, item.name, rawUsername);
		} else {
			malformed += 1;
			continue;
		}
		const trimmedUsername = typeof rawUsername === 'string' ? rawUsername.trim() : '';
		const validUsername =
			trimmedUsername &&
			LIBERAPAY_USERNAME_PATTERN.test(trimmedUsername) &&
			!hasPlaceholderText(trimmedUsername)
				? trimmedUsername
				: null;
		const displayName = cleanDisplayName(rawName) ?? cleanDisplayName(validUsername);
		if (!displayName) {
			malformed += 1;
			continue;
		}
		const url = validUsername ? `https://liberapay.com/${validUsername}` : null;
		const supporter = createSupporter('liberapay', displayName, url);
		if (!supporter) {
			malformed += 1;
			continue;
		}
		supporters.push(supporter);
	}
	if (items.length > 0 && supporters.length === 0 && malformed > 0) {
		throw new Error('Liberapay patrons: malformed response');
	}
	return { skipped: false, supporters };
}

const OPEN_COLLECTIVE_QUERY = `query PartyPlayerPublicBackers($slug: String!, $limit: Int!, $offset: Int!) {
  account(slug: $slug) {
    ... on Collective {
      members(role: BACKER, limit: $limit, offset: $offset) {
        totalCount
        nodes {
          account {
            name
            slug
            isIncognito
          }
        }
      }
    }
  }
}`;

export async function fetchOpenCollectiveSupporters({
	slug,
	fetchImpl = globalThis.fetch,
	timeoutMs = DEFAULT_TIMEOUT_MS,
	maxPages = MAX_OPEN_COLLECTIVE_PAGES,
	endpoint = OPEN_COLLECTIVE_GRAPHQL_ENDPOINT
} = {}) {
	if (!slug) return { skipped: true, reason: 'unconfigured', supporters: [] };
	if (!OPEN_COLLECTIVE_SLUG_PATTERN.test(slug) || hasPlaceholderText(slug)) {
		throw new Error('Open Collective: configured slug is invalid');
	}
	if (typeof endpoint !== 'string' || !endpoint.startsWith('https://')) {
		throw new Error('Open Collective: endpoint must use HTTPS');
	}
	const supporters = [];
	let offset = 0;
	for (let page = 0; page < maxPages; page += 1) {
		const data = await fetchJson({
			fetchImpl,
			url: endpoint,
			init: {
				method: 'POST',
				headers: {
					Accept: 'application/json',
					'Content-Type': 'application/json',
					'User-Agent': 'party-player-funding-updater'
				},
				body: JSON.stringify({
					query: OPEN_COLLECTIVE_QUERY,
					variables: { slug, limit: OPEN_COLLECTIVE_PAGE_SIZE, offset }
				})
			},
			label: 'Open Collective',
			timeoutMs
		});
		if (!isPlainObject(data)) throw new Error('Open Collective: malformed response');
		if (Array.isArray(data.errors) && data.errors.length > 0) {
			throw new Error(`Open Collective GraphQL request failed (${data.errors.length} error(s))`);
		}
		const account = isPlainObject(data.data) ? data.data.account : null;
		if (!isPlainObject(account)) {
			throw new Error('Open Collective: account not found or malformed response');
		}
		const members = account.members;
		if (!isPlainObject(members) || !Array.isArray(members.nodes)) {
			throw new Error('Open Collective: malformed members response');
		}
		const nodes = members.nodes;
		let malformed = 0;
		let mapped = 0;
		for (const node of nodes) {
			if (!isPlainObject(node) || !isPlainObject(node.account)) {
				malformed += 1;
				continue;
			}
			const accountData = node.account;
			if (accountData.isIncognito === true) continue;
			const rawSlug = typeof accountData.slug === 'string' ? accountData.slug.trim() : '';
			const validSlug =
				OPEN_COLLECTIVE_SLUG_PATTERN.test(rawSlug) && !hasPlaceholderText(rawSlug) ? rawSlug : null;
			const displayName = cleanDisplayName(accountData.name) ?? cleanDisplayName(validSlug);
			if (!displayName) {
				malformed += 1;
				continue;
			}
			const url = validSlug ? `https://opencollective.com/${validSlug}` : null;
			const supporter = createSupporter('open_collective', displayName, url);
			if (supporter) {
				supporters.push(supporter);
				mapped += 1;
			} else {
				malformed += 1;
			}
		}
		if (nodes.length > 0 && mapped === 0 && malformed > 0) {
			throw new Error('Open Collective: malformed member entries');
		}
		const totalCount =
			typeof members.totalCount === 'number' && Number.isFinite(members.totalCount)
				? members.totalCount
				: null;
		offset += nodes.length;
		if (nodes.length === 0) break;
		if (totalCount !== null && offset >= totalCount) break;
		if (nodes.length < OPEN_COLLECTIVE_PAGE_SIZE) break;
		if (page === maxPages - 1) throw new Error('Open Collective: pagination limit reached');
	}
	return { skipped: false, supporters };
}

function normalizeTimestamp(value) {
	const date = value instanceof Date ? value : new Date(value);
	if (Number.isNaN(date.getTime())) {
		throw new Error('Invalid timestamp for supporters snapshot');
	}
	return date.toISOString();
}

function pluralizeEntries(count) {
	return `${count} existing ${count === 1 ? 'entry' : 'entries'}`;
}

function sameSupporterContent(left, right) {
	return JSON.stringify(normalizeSupporters(left)) === JSON.stringify(normalizeSupporters(right));
}

export async function buildUpdatedSnapshot({
	config,
	existingSnapshot = null,
	token = process.env.FUNDING_SPONSORS_TOKEN ?? '',
	fetchImpl = globalThis.fetch,
	now = new Date(),
	timeoutMs = DEFAULT_TIMEOUT_MS,
	maxGithubPages = MAX_GITHUB_PAGES,
	maxOpenCollectivePages = MAX_OPEN_COLLECTIVE_PAGES
} = {}) {
	const configResult = validateConfigData(config);
	if (configResult.errors.length > 0) {
		throw new Error(`Invalid funding config: ${configResult.errors.join('; ')}`);
	}
	const hasExisting = existingSnapshot !== null && existingSnapshot !== undefined;
	if (hasExisting) {
		const existingErrors = validateSupportersData(existingSnapshot);
		if (existingErrors.length > 0) {
			throw new Error(`Invalid existing supporters snapshot: ${existingErrors.join('; ')}`);
		}
	}
	const existingSupporters = hasExisting && Array.isArray(existingSnapshot.supporters)
		? existingSnapshot.supporters
		: [];
	const existingByPlatform = new Map(
		SUPPORTER_PLATFORMS.map((platform) => [
			platform,
			existingSupporters.filter((entry) => entry.platform === platform)
		])
	);
	const configured = configResult.configuredChannels;
	const sourceDefinitions = [
		{
			platform: 'github_sponsors',
			label: 'GitHub Sponsors',
			configured: configured.get('github_sponsors'),
			fetch: (configEntry) =>
				fetchGitHubSponsors({
					username: configEntry.username,
					token,
					fetchImpl,
					timeoutMs,
					maxPages: maxGithubPages
				})
		},
		{
			platform: 'liberapay',
			label: 'Liberapay',
			configured: configured.get('liberapay'),
			fetch: (configEntry) =>
				fetchLiberapaySupporters({ username: configEntry.username, fetchImpl, timeoutMs })
		},
		{
			platform: 'open_collective',
			label: 'Open Collective',
			configured: configured.get('open_collective'),
			fetch: (configEntry) =>
				fetchOpenCollectiveSupporters({
					slug: configEntry.username,
					fetchImpl,
					timeoutMs,
					maxPages: maxOpenCollectivePages
				})
		}
	];

	const warnings = [];
	const sources = [];
	const nextByPlatform = new Map();
	for (const source of sourceDefinitions) {
		const retained = existingByPlatform.get(source.platform) ?? [];
		if (!source.configured) {
			nextByPlatform.set(source.platform, retained);
			sources.push({
				platform: source.platform,
				status: 'skipped',
				reason: 'unconfigured',
				count: retained.length
			});
			continue;
		}
		try {
			const result = await source.fetch(source.configured);
			if (result.skipped) {
				nextByPlatform.set(source.platform, retained);
				const detail =
					result.reason === 'missing_token' ? 'FUNDING_SPONSORS_TOKEN not set' : result.reason;
				warnings.push(
					`${source.label} skipped (${detail}); retained ${pluralizeEntries(retained.length)}.`
				);
				sources.push({
					platform: source.platform,
					status: 'skipped',
					reason: result.reason,
					count: retained.length
				});
			} else {
				nextByPlatform.set(source.platform, result.supporters);
				sources.push({
					platform: source.platform,
					status: 'updated',
					count: result.supporters.length
				});
			}
		} catch (error) {
			nextByPlatform.set(source.platform, retained);
			const detail = sanitizeErrorMessage(error, [token]);
			warnings.push(
				`${source.label} update failed (${detail}); retained ${pluralizeEntries(retained.length)}.`
			);
			sources.push({
				platform: source.platform,
				status: 'retained',
				error: detail,
				count: retained.length
			});
		}
	}

	const combined = [];
	for (const platform of SUPPORTER_PLATFORMS) {
		combined.push(...(nextByPlatform.get(platform) ?? []));
	}
	const normalized = normalizeSupporters(combined);
	const contentChanged = !hasExisting || !sameSupporterContent(existingSupporters, normalized);
	let snapshot;
	if (!contentChanged) {
		snapshot = existingSnapshot;
	} else {
		snapshot = {
			schema_version: SCHEMA_VERSION,
			updated_at: normalizeTimestamp(now),
			supporters: normalized
		};
		const validationErrors = validateSupportersData(snapshot);
		if (validationErrors.length > 0) {
			throw new Error(`Generated supporters snapshot failed validation: ${validationErrors.join('; ')}`);
		}
	}
	return { snapshot, changed: contentChanged, warnings, sources };
}

export async function writeFileAtomic(filePath, text) {
	const directory = path.dirname(filePath);
	await fs.mkdir(directory, { recursive: true });
	const tempPath = path.join(
		directory,
		`.${path.basename(filePath)}.${process.pid}.${randomUUID()}.tmp`
	);
	try {
		await fs.writeFile(tempPath, text, { encoding: 'utf8', mode: 0o644 });
		await fs.rename(tempPath, filePath);
	} catch (error) {
		try {
			await fs.unlink(tempPath);
		} catch {
			// Ignore cleanup errors for a failed temporary file.
		}
		throw error;
	}
}

export async function runUpdate({
	root = DEFAULT_ROOT,
	configPath = path.join(root, CONFIG_PATH),
	supportersPath = path.join(root, SUPPORTERS_PATH),
	token = process.env.FUNDING_SPONSORS_TOKEN ?? '',
	fetchImpl = globalThis.fetch,
	now = new Date(),
	dryRun = false,
	check = false,
	timeoutMs = DEFAULT_TIMEOUT_MS
} = {}) {
	let config;
	try {
		config = JSON.parse(await fs.readFile(configPath, 'utf8'));
	} catch (error) {
		throw new Error(`Funding config could not be read as JSON (${sanitizeErrorMessage(error, [token])})`);
	}
	let existingSnapshot = null;
	let existingText;
	try {
		existingText = await fs.readFile(supportersPath, 'utf8');
	} catch (error) {
		if (error?.code !== 'ENOENT') {
			throw new Error(`Supporters snapshot could not be read (${sanitizeErrorMessage(error, [token])})`);
		}
	}
	if (existingText !== undefined) {
		try {
			existingSnapshot = JSON.parse(existingText);
		} catch {
			throw new Error('Existing supporters snapshot is not valid JSON');
		}
	}
	const result = await buildUpdatedSnapshot({
		config,
		existingSnapshot,
		token,
		fetchImpl,
		now,
		timeoutMs
	});
	const output = `${JSON.stringify(result.snapshot, null, '\t')}\n`;
	let written = false;
	if (result.changed && !dryRun && !check) {
		await writeFileAtomic(supportersPath, output);
		written = true;
	}
	return { ...result, output, written, wouldChange: result.changed };
}

const isMain = process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);

if (isMain) {
	const args = process.argv.slice(2);
	let dryRun = false;
	let check = false;
	for (const arg of args) {
		if (arg === '--dry-run') dryRun = true;
		else if (arg === '--check') check = true;
		else if (arg === '-h' || arg === '--help') {
			console.log('Usage: node scripts/update-supporters.mjs [--dry-run | --check]');
			console.log('  --dry-run  Fetch, validate and print status without writing supporters.json');
			console.log('  --check    Exit 1 when supporters.json would change');
			process.exit(0);
		} else {
			console.error(`Unknown argument: ${arg}`);
			process.exit(2);
		}
	}
	const token = process.env.FUNDING_SPONSORS_TOKEN ?? '';
	try {
		const result = await runUpdate({ dryRun: dryRun || check, check, token });
		for (const warning of result.warnings) {
			console.warn(`funding: warning: ${redactSecrets(warning, [token])}`);
		}
		for (const source of result.sources) {
			const reason = source.reason ? ` [${source.reason}]` : '';
			console.log(
				`funding: ${source.platform}: ${source.status} (${source.count} public ` +
					`${source.count === 1 ? 'entry' : 'entries'})${reason}`
			);
		}
		if (result.changed) {
			if (check) {
				console.log(
					`funding: supporters snapshot is out of date (${result.snapshot.supporters.length} supporter(s)).`
				);
				process.exitCode = 1;
			} else if (dryRun) {
				console.log(
					`funding: supporters snapshot would change (${result.snapshot.supporters.length} supporter(s)); not writing (dry run).`
				);
			} else {
				console.log(
					`funding: updated supporters snapshot (${result.snapshot.supporters.length} supporter(s)).`
				);
			}
		} else {
			console.log('funding: supporters snapshot unchanged.');
		}
	} catch (error) {
		console.error(`funding: ${sanitizeErrorMessage(error, [token])}`);
		process.exitCode = 1;
	}
}
