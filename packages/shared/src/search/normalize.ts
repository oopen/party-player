import { cleanArtist, cleanText, normalizeArtistFilter, safeSameOriginPath } from '../text';

export type SearchOrigin = 'cache' | 'folder';

export type QualityTier = 'lossless' | 'high' | 'medium' | 'low' | 'unknown';

export interface QualityInfoLike {
	tier?: QualityTier | string | null;
	codec?: string | null;
	container?: string | null;
	bitrate_kbps?: number | null;
	protocol?: string | null;
}

export interface SearchSourceLike {
	provider: string;
	source_id: string;
	cached?: boolean;
	origin?: SearchOrigin | string | null;
	quality?: QualityInfoLike | null;
}

export interface SearchResultLike {
	provider: string;
	source_id: string;
	title: string;
	artist?: string | null;
	author?: string | null;
	duration_secs?: number | null;
	thumbnail_url?: string | null;
	cached?: boolean;
	origin?: SearchOrigin | string | null;
	local?: boolean;
	album?: string | null;
	album_artist?: string | null;
	track_number?: number | null;
	year?: number | null;
	merge_key?: string | null;
	sources?: SearchSourceLike[];
	quality?: QualityInfoLike | null;
}

export interface SearchSuggestionLike {
	kind: 'artist' | 'query';
	text: string;
	artist?: string | null;
	provider?: string | null;
	icon_url?: string | null;
	cached: boolean;
	local: boolean;
}

export interface SearchAlbumRow<T extends SearchResultLike = SearchResultLike> {
	kind: 'album' | 'track';
	key: string;
	album: string;
	artist: string;
	artwork_url: string | null;
	year: number | null;
	items: T[];
	item: T;
}

const BRACKET_NOISE =
	/\[(?:\s*(?:official\s+)?(?:music\s+)?(?:video|audio|lyric[s]?|visualizer|hd|4k|remaster(?:ed)?(?:\s+\d{4})?|explicit|clean)\s*)\]|\((?:\s*(?:official\s+)?(?:music\s+)?(?:video|audio|lyric[s]?|visualizer|hd|4k|remaster(?:ed)?(?:\s+\d{4})?|explicit|clean)\s*)\)/gi;

const TRAILING_NOISE =
	/\s*[-–—]\s*(?:(?:official\s+)?(?:music\s+)?(?:video|audio)|lyric[s]?\s+video|visualizer|hd|4k|remaster(?:ed)?(?:\s+\d{4})?)\s*$/gi;

const REMIX_SUFFIX = /\s*[-–—]\s*(?:radio\s+edit|extended\s+mix|club\s+mix|remix|mix)\s*$/gi;

/**
 * Normalizes display/search text for deterministic dedupe and merge fallback:
 * strips accents, common noisy title suffixes, punctuation and casing differences.
 */
export function normalizeText(value: unknown, options: { stripRemix?: boolean } = {}): string {
	let text = cleanText(value);
	if (!text) return '';
	text = text.normalize('NFKD').replace(/[\u0300-\u036f]/g, '');
	text = text.replace(BRACKET_NOISE, ' ');
	let previous = '';
	while (text !== previous) {
		previous = text;
		text = text.replace(TRAILING_NOISE, ' ');
		if (options.stripRemix !== false) text = text.replace(REMIX_SUFFIX, ' ');
	}
	return text
		.toLowerCase()
		.replace(/['’`]/g, '')
		.replace(/[^\p{L}\p{N}]+/gu, ' ')
		.replace(/\s+/g, ' ')
		.trim();
}

/** Normalizes a free-form search query while preserving readable case. */
export function normalizeQuery(value: unknown): string {
	return cleanText(value);
}

export function trackKey(provider: string | null | undefined, sourceId: string | null | undefined) {
	return `${provider ?? ''}:${sourceId ?? ''}`;
}

/** Stable `provider:source_id` key for a result. */
export function searchKey(
	itemOrProvider: SearchResultLike | string | null | undefined,
	sourceId?: string | null
): string {
	if (itemOrProvider && typeof itemOrProvider === 'object') {
		return trackKey(itemOrProvider.provider, itemOrProvider.source_id);
	}
	return trackKey(itemOrProvider ?? '', sourceId);
}

export function resultKey(item: Pick<SearchResultLike, 'provider' | 'source_id'>): string {
	return trackKey(item.provider, item.source_id);
}

/** Stable display identity: accepted backend merge key when present, else provider:source_id. */
export function resultIdentity(item: SearchResultLike): string {
	const mergeKey = typeof item.merge_key === 'string' ? item.merge_key.trim() : '';
	return mergeKey || resultKey(item);
}

export function resultSources(item: SearchResultLike): SearchSourceLike[] {
	const rawSources = Array.isArray(item.sources)
		? item.sources.filter(
				(source): source is SearchSourceLike =>
					Boolean(source) &&
					typeof source.provider === 'string' &&
					source.provider.length > 0 &&
					typeof source.source_id === 'string' &&
					source.source_id.length > 0
			)
		: [];
	const primary: SearchSourceLike = {
		provider: item.provider,
		source_id: item.source_id,
		cached: Boolean(item.cached),
		origin: item.origin ?? null,
		quality: item.quality ?? null
	};
	if (rawSources.length === 0) return [primary];
	const primaryKey = resultKey(item);
	const primaryIndex = rawSources.findIndex(
		(source) => trackKey(source.provider, source.source_id) === primaryKey
	);
	if (primaryIndex === 0) return rawSources;
	if (primaryIndex > 0) {
		const ordered = [...rawSources];
		const match = ordered.splice(primaryIndex, 1)[0];
		return match ? [match, ...ordered] : rawSources;
	}
	return [primary, ...rawSources];
}

export function selectSourceForResult(
	item: SearchResultLike,
	selectedKey?: string | null
): SearchSourceLike {
	const sources = resultSources(item);
	if (selectedKey) {
		const match = sources.find(
			(source) => trackKey(source.provider, source.source_id) === selectedKey
		);
		if (match) return match;
	}
	return (
		sources[0] ?? {
			provider: item.provider,
			source_id: item.source_id,
			cached: Boolean(item.cached),
			origin: item.origin ?? null,
			quality: item.quality ?? null
		}
	);
}

export function resultMatchesProvider(item: SearchResultLike, provider: string): boolean {
	if (provider === 'all') return true;
	if (item.provider === provider) return true;
	return resultSources(item).some((source) => source.provider === provider);
}

export function resultBadgeState(
	item: SearchResultLike,
	selectedSource?: SearchSourceLike | null
): { cached: boolean; local: boolean; origin: string | null } {
	const provider = selectedSource?.provider ?? item.provider;
	const origin = selectedSource ? (selectedSource.origin ?? null) : (item.origin ?? null);
	const isPrimarySelection = Boolean(
		selectedSource &&
		selectedSource.provider === item.provider &&
		selectedSource.source_id === item.source_id
	);
	const cached = selectedSource
		? Boolean(selectedSource.cached) || origin === 'cache'
		: Boolean(item.cached) || origin === 'cache';
	const local =
		provider === 'local' ||
		origin === 'folder' ||
		((!selectedSource || isPrimarySelection) && Boolean(item.local));
	return { cached, local, origin };
}

/** Composite normalized title+artist+duration key (no provider prefix) for fallback merge. */
export function compositeSearchKey(item: SearchResultLike): string | null {
	const title = normalizeText(item.title);
	const artist = normalizeText(cleanArtist(item.artist ?? item.author) ?? '');
	const duration =
		typeof item.duration_secs === 'number' &&
		Number.isFinite(item.duration_secs) &&
		item.duration_secs > 0
			? Math.round(item.duration_secs)
			: null;
	if (!title || !artist || duration == null) return null;
	return `${title}|${artist}|${duration}`;
}

/** Removes duplicate results by merge identity, source key and normalized metadata key. */
export function dedupeResults<T extends SearchResultLike>(
	items: readonly T[],
	existing: readonly T[] = []
): { items: T[]; added: number } {
	const seenIdentities = new Set<string>();
	const seenSources = new Set<string>();
	const seenComposites = new Set<string>();
	const out: T[] = [];
	const seed = (item: T) => {
		seenIdentities.add(resultIdentity(item));
		seenSources.add(resultKey(item));
		for (const source of resultSources(item)) {
			seenSources.add(trackKey(source.provider, source.source_id));
		}
		const composite = compositeSearchKey(item);
		if (composite) seenComposites.add(composite);
	};
	for (const item of existing) {
		seed(item);
		out.push(item);
	}
	let added = 0;
	for (const item of items) {
		const identity = resultIdentity(item);
		const primaryKey = resultKey(item);
		const composite = compositeSearchKey(item);
		if (seenIdentities.has(identity) || seenSources.has(primaryKey)) continue;
		if (composite && seenComposites.has(composite)) continue;
		seed(item);
		out.push(item);
		added += 1;
	}
	return { items: out, added };
}

/** Client-side page merge used by search pagination; never revives duplicate rows. */
export function mergeSearchResults<T extends SearchResultLike>(
	existing: readonly T[],
	incoming: readonly T[]
): { items: T[]; added: number } {
	return dedupeResults(incoming, existing);
}

/** Client-side alias kept for parity with Master discovery helpers. */
export function mergeSearchResultPages<T extends SearchResultLike>(
	existing: readonly T[],
	incoming: readonly T[]
): { items: T[]; added: number } {
	return mergeSearchResults(existing, incoming);
}

export function normalizeSuggestions(raw: unknown): SearchSuggestionLike[] {
	let list: unknown = raw;
	if (raw && !Array.isArray(raw) && typeof raw === 'object' && 'suggestions' in raw) {
		list = (raw as { suggestions?: unknown }).suggestions;
	}
	if (!Array.isArray(list)) return [];
	const suggestions: SearchSuggestionLike[] = [];
	const seen = new Set<string>();
	for (const entry of list) {
		const normalized = normalizeSuggestionEntry(entry);
		if (!normalized) continue;
		const dedupeKey =
			normalized.kind === 'artist'
				? `artist:${(normalized.artist ?? normalized.text).toLowerCase()}`
				: `query:${normalized.text.toLowerCase()}`;
		if (seen.has(dedupeKey)) continue;
		seen.add(dedupeKey);
		suggestions.push(normalized);
		if (suggestions.length >= 8) break;
	}
	return suggestions;
}

function normalizeSuggestionEntry(entry: unknown): SearchSuggestionLike | null {
	if (typeof entry === 'string') {
		const text = entry.trim();
		if (!text) return null;
		return { kind: 'query', text, cached: false, local: false };
	}
	if (!entry || typeof entry !== 'object') return null;
	const record = entry as Record<string, unknown>;
	const rawKind = typeof record.kind === 'string' ? record.kind.trim().toLowerCase() : '';
	const artistText = cleanArtist(record.artist);
	const rawText =
		typeof record.text === 'string'
			? record.text
			: typeof record.label === 'string'
				? record.label
				: typeof record.query === 'string'
					? record.query
					: '';
	const text = cleanText(rawText) || (artistText ?? '');
	if (!text) return null;
	const kind: SearchSuggestionLike['kind'] =
		rawKind === 'artist'
			? 'artist'
			: rawKind === 'query'
				? 'query'
				: artistText
					? 'artist'
					: 'query';
	const rawProvider = cleanText(record.provider).toLowerCase();
	const provider =
		rawProvider === 'youtube' || rawProvider === 'soundcloud' || rawProvider === 'local'
			? rawProvider
			: undefined;
	const iconUrl = safeSameOriginPath(record.icon_url);
	return {
		kind,
		text: Array.from(text).slice(0, 200).join(''),
		artist:
			kind === 'artist'
				? (limitChars(artistText ?? text, 200) ?? text)
				: (limitChars(artistText ?? '', 200) ?? undefined),
		provider,
		icon_url: iconUrl,
		cached: record.cached === true || Boolean(record.cached),
		local: record.local === true || provider === 'local'
	};
}

function limitChars(value: string, max: number): string | null {
	const clean = cleanText(value);
	if (!clean) return null;
	const chars = Array.from(clean);
	return chars.length > max ? chars.slice(0, max).join('').trim() || null : chars.join('');
}

export function structuredErrorCode(error: unknown): string | null {
	if (!error) return null;
	if (typeof error === 'string') {
		const trimmed = error.trim();
		if (!trimmed) return null;
		if (/^[a-z][a-z0-9_]*$/.test(trimmed)) return trimmed;
		try {
			const parsed = JSON.parse(trimmed) as unknown;
			const parsedCode = structuredErrorCode(parsed);
			if (parsedCode) return parsedCode;
		} catch {
			// Plain error text below.
		}
		if (/\bcursor_expired\b/.test(trimmed)) return 'cursor_expired';
		if (/\binvalid_artist\b/.test(trimmed)) return 'invalid_artist';
		if (/\binvalid_quality_batch\b/.test(trimmed)) return 'invalid_quality_batch';
		return null;
	}
	if (typeof error === 'object') {
		const record = error as Record<string, unknown>;
		if (typeof record.code === 'string' && record.code.trim()) return record.code.trim();
		if ('error' in record) {
			const nested = structuredErrorCode(record.error);
			if (nested) return nested;
		}
		if ('message' in record) {
			const nested = structuredErrorCode(record.message);
			if (nested) return nested;
		}
	}
	return null;
}

export function isCursorExpiredError(error: unknown): boolean {
	if (structuredErrorCode(error) === 'cursor_expired') return true;
	let text = '';
	if (typeof error === 'string') text = error;
	else if (error instanceof Error) text = error.message;
	else if (error && typeof error === 'object') {
		try {
			text = JSON.stringify(error);
		} catch {
			text = '';
		}
	}
	return /cursor[ _-]?expired|search session expired/i.test(text);
}

export function normalizeQualityInfo(raw: unknown): QualityInfoLike | null {
	if (!raw || typeof raw !== 'object') return null;
	const record = raw as Record<string, unknown>;
	const tiers = new Set(['lossless', 'high', 'medium', 'low', 'unknown']);
	const rawTier = cleanText(record.tier).toLowerCase();
	const tier = tiers.has(rawTier) ? (rawTier as QualityTier) : 'unknown';
	const textField = (value: unknown, max: number): string | null => {
		const clean = cleanText(value).toLowerCase();
		if (!clean || clean.length > max) return null;
		return clean;
	};
	const codec = textField(record.codec, 32);
	const container = textField(record.container, 16);
	const protocol = textField(record.protocol, 32);
	let bitrate: number | null = null;
	if (typeof record.bitrate_kbps === 'number' && Number.isFinite(record.bitrate_kbps)) {
		const rounded = Math.round(record.bitrate_kbps);
		if (rounded >= 1 && rounded <= 10000) bitrate = rounded;
	}
	if (tier === 'unknown' && !codec && !container && !bitrate && !protocol) return null;
	return { tier, codec, container, bitrate_kbps: bitrate, protocol };
}

export function qualityLabel(quality: QualityInfoLike | null | undefined): string {
	if (!quality) return '';
	const tier = quality.tier ?? 'unknown';
	const codec = cleanText(quality.codec).toUpperCase();
	const container = cleanText(quality.container).toUpperCase();
	const protocol = cleanText(quality.protocol).toUpperCase();
	const bitrate =
		typeof quality.bitrate_kbps === 'number' &&
		Number.isFinite(quality.bitrate_kbps) &&
		quality.bitrate_kbps > 0
			? Math.round(quality.bitrate_kbps)
			: null;
	let label = '';
	if (tier === 'lossless') {
		label = codec ? `${codec} lossless` : 'Lossless';
	} else if (codec && bitrate) {
		label = `${codec} ${bitrate} kbps`;
	} else if (bitrate) {
		label = `${bitrate} kbps`;
	} else if (codec) {
		label = codec;
	} else if (container) {
		label = container;
	} else if (tier === 'high') {
		label = 'High quality';
	} else if (tier === 'medium') {
		label = 'Medium quality';
	} else if (tier === 'low') {
		label = 'Low quality';
	}
	if (!label) return '';
	if (codec && container && container !== codec && (container === 'M4A' || container === 'MP4')) {
		label = `${label} ${container}`;
	}
	if (protocol === 'HLS' || protocol === 'M3U8') label = `HLS ${label}`;
	else if (protocol === 'DASH') label = `DASH ${label}`;
	return label;
}

export function bestQualityFromList(
	qualities: Array<QualityInfoLike | null | undefined>
): QualityInfoLike | null {
	const rank: Record<string, number> = { lossless: 4, high: 3, medium: 2, low: 1, unknown: 0 };
	let best: QualityInfoLike | null = null;
	let bestScore = -1;
	for (const quality of qualities) {
		if (!quality) continue;
		const tierScore = rank[quality.tier ?? 'unknown'] ?? 0;
		const bitrate =
			typeof quality.bitrate_kbps === 'number' && Number.isFinite(quality.bitrate_kbps)
				? Math.max(0, quality.bitrate_kbps)
				: 0;
		if (
			tierScore === 0 &&
			bitrate === 0 &&
			!cleanText(quality.codec) &&
			!cleanText(quality.container)
		) {
			continue;
		}
		const score = tierScore * 1_000_000 + bitrate;
		if (score > bestScore) {
			best = quality;
			bestScore = score;
		}
	}
	return best;
}

function normalizeAlbumKeyPart(value: string): string {
	return value
		.normalize('NFKD')
		.replace(/[\u0300-\u036f]/g, '')
		.toLowerCase()
		.replace(/[^\p{L}\p{N}]+/gu, ' ')
		.replace(/\s+/g, ' ')
		.trim();
}

/** Groups visible results under album rows when at least two tracks share album+artist. */
export function groupSearchResultRows<T extends SearchResultLike>(
	results: readonly T[]
): SearchAlbumRow<T>[] {
	const buckets = new Map<
		string,
		{ album: string; artist: string; year: number | null; items: T[] }
	>();
	for (const item of results) {
		const album = cleanText(item.album);
		const artist = cleanArtist(item.artist) ?? cleanArtist(item.album_artist);
		if (!album || !artist) continue;
		const albumKey = normalizeAlbumKeyPart(album);
		const artistKey = normalizeAlbumKeyPart(artist);
		if (!albumKey || !artistKey) continue;
		const key = `${albumKey}|${artistKey}`;
		const year = typeof item.year === 'number' && Number.isFinite(item.year) ? item.year : null;
		const bucket = buckets.get(key);
		if (bucket) {
			bucket.items.push(item);
			if (bucket.year == null && year != null) bucket.year = year;
		} else {
			buckets.set(key, { album, artist, year, items: [item] });
		}
	}
	const groups = new Map<string, SearchAlbumRow<T>>();
	for (const [rawKey, bucket] of buckets) {
		const first = bucket.items[0];
		if (!first || bucket.items.length < 2) continue;
		groups.set(rawKey, {
			kind: 'album',
			key: `album:${rawKey}`,
			album: bucket.album,
			artist: bucket.artist,
			artwork_url: first.thumbnail_url ?? null,
			year: bucket.year,
			items: bucket.items,
			item: first
		});
	}
	const emitted = new Set<string>();
	const rows: SearchAlbumRow<T>[] = [];
	for (const item of results) {
		const album = cleanText(item.album);
		const artist = cleanArtist(item.artist) ?? cleanArtist(item.album_artist);
		if (album && artist) {
			const rawKey = `${normalizeAlbumKeyPart(album)}|${normalizeAlbumKeyPart(artist)}`;
			const group = groups.get(rawKey);
			if (group) {
				if (emitted.has(rawKey)) continue;
				emitted.add(rawKey);
				rows.push(group);
				continue;
			}
		}
		rows.push({
			kind: 'track',
			key: `track:${resultIdentity(item)}`,
			album: '',
			artist: '',
			artwork_url: null,
			year: null,
			items: [item],
			item
		});
	}
	return rows;
}

export function artistMonogram(name: string | null | undefined): string {
	const parts = cleanText(name ?? '')
		.split(/\s+/)
		.filter(Boolean);
	if (parts.length === 0) return '?';
	const first = Array.from(parts[0])[0] ?? '';
	const last = parts.length > 1 ? (Array.from(parts[parts.length - 1])[0] ?? '') : '';
	return `${first}${last}`.toUpperCase() || '?';
}

export { normalizeArtistFilter };
