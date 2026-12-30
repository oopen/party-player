import type {
	MusicSearchResult,
	PartySnapshot,
	QualityInfo,
	QualityTier,
	SearchOrigin,
	SearchSuggestion,
	SearchSource
} from './api';
import type { MessageKey } from './i18n';

export type QueueButtonState = 'idle' | 'submitting' | 'queued' | 'playing';

export interface QualityLabelDescriptor {
	key: MessageKey;
	params?: Record<string, string | number>;
}

export interface SearchResultRow {
	kind: 'album' | 'track';
	key: string;
	album: string;
	artist: string;
	artwork_url: string | null;
	year: number | null;
	items: MusicSearchResult[];
	item: MusicSearchResult;
}

const QUALITY_TIER_RANK: Record<QualityTier, number> = {
	lossless: 4,
	high: 3,
	medium: 2,
	low: 1,
	unknown: 0
};

const PROVIDER_TOKEN_LABELS: Record<string, string> = {
	opus: 'Opus',
	aac: 'AAC',
	mp3: 'MP3',
	flac: 'FLAC',
	vorbis: 'Vorbis',
	wav: 'WAV',
	alac: 'ALAC',
	pcm: 'PCM',
	m4a: 'M4A',
	webm: 'WebM',
	ogg: 'Ogg',
	oga: 'Oga',
	mp4: 'MP4',
	hls: 'HLS',
	dash: 'DASH',
	progressive: 'Progressive'
};

/** Stable `provider:source_id` key used by snapshots, queues and quality caches. */
export function trackKey(provider: string | null | undefined, sourceId: string | null | undefined) {
	return `${provider ?? ''}:${sourceId ?? ''}`;
}

/** Strips control characters and collapses whitespace; returns an empty string if blank. */
export function cleanText(value: unknown): string {
	if (typeof value !== 'string') return '';
	return value
		.replace(/[\u0000-\u001f\u007f]/g, ' ')
		.replace(/\s+/g, ' ')
		.trim();
}

/** Canonical artist text: bounded, control-free and omitted when blank. */
export function cleanArtist(value: unknown): string | null {
	const clean = cleanText(value);
	if (!clean) return null;
	const chars = Array.from(clean);
	return chars.length > 0 ? chars.join('') : null;
}

/** Validates/normalizes the explicit artist filter (max 200 Unicode scalars). */
export function normalizeArtistFilter(value: string | null | undefined): string | null {
	const clean = cleanArtist(value);
	if (!clean) return null;
	const chars = Array.from(clean);
	const bounded = chars.slice(0, 200).join('').trim();
	return bounded || null;
}

export function resultKey(item: Pick<MusicSearchResult, 'provider' | 'source_id'>): string {
	return trackKey(item.provider, item.source_id);
}

/** Defensive client identity: backend merge key when present, else provider:source_id. */
export function resultIdentity(item: MusicSearchResult): string {
	const mergeKey = typeof item.merge_key === 'string' ? item.merge_key.trim() : '';
	return mergeKey || resultKey(item);
}

/** Merged source references, falling back to a synthesized primary source ref. */
export function resultSources(item: MusicSearchResult): SearchSource[] {
	const sources = Array.isArray(item.sources)
		? item.sources.filter(
				(source): source is SearchSource =>
					Boolean(source) &&
					typeof source.provider === 'string' &&
					source.provider.length > 0 &&
					typeof source.source_id === 'string' &&
					source.source_id.length > 0
			)
		: [];
	if (sources.length > 0) {
		const primaryKey = resultKey(item);
		const primaryIndex = sources.findIndex(
			(source) => trackKey(source.provider, source.source_id) === primaryKey
		);
		if (primaryIndex === 0) return sources;
		if (primaryIndex > 0) {
			const ordered = [...sources];
			const primary = ordered.splice(primaryIndex, 1)[0];
			if (primary) return [primary, ...ordered];
		}
		return [
			{
				provider: item.provider,
				source_id: item.source_id,
				cached: Boolean(item.cached),
				origin: item.origin ?? null,
				quality: item.quality ?? null
			},
			...sources
		];
	}
	return [
		{
			provider: item.provider,
			source_id: item.source_id,
			cached: Boolean(item.cached),
			origin: item.origin ?? null,
			quality: item.quality ?? null
		}
	];
}

/** Resolves the selected source ref for a result, defaulting to the deterministic primary. */
export function selectSourceForResult(
	item: MusicSearchResult,
	selectedKey?: string | null
): SearchSource {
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

/** Provider filter matches the primary source or any merged source. */
export function resultMatchesProvider(item: MusicSearchResult, provider: string): boolean {
	if (provider === 'all') return true;
	if (item.provider === provider) return true;
	return resultSources(item).some((source) => source.provider === provider);
}

export function resultBadgeState(
	item: MusicSearchResult,
	selectedSource?: SearchSource | null
): { cached: boolean; local: boolean; origin: SearchOrigin | null } {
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

/** Derived queue button state from the authoritative snapshot and in-flight submit key. */
export function deriveQueueState(
	provider: string | null | undefined,
	sourceId: string | null | undefined,
	snapshot: PartySnapshot | null | undefined,
	submittingKey?: string | null,
	submittingKeys?: ReadonlySet<string> | null
): QueueButtonState {
	if (!provider || !sourceId) return 'idle';
	const key = trackKey(provider, sourceId);
	const current = snapshot?.current_playback;
	if (current && current.provider === provider && current.source_id === sourceId) return 'playing';
	const pending = snapshot?.pending_proposals ?? [];
	if (pending.some((item) => item.provider === provider && item.source_id === sourceId)) {
		return 'queued';
	}
	if (submittingKey === key || submittingKeys?.has(key)) return 'submitting';
	return 'idle';
}

/**
 * Merged-result aware queue state: any merged source matching playback/pending state
 * locks the whole row so a different source cannot double-queue the same track.
 */
export function deriveResultQueueState(
	item: MusicSearchResult,
	selectedSource: SearchSource | null | undefined,
	snapshot: PartySnapshot | null | undefined,
	submittingKey?: string | null
): QueueButtonState {
	const keys = new Set<string>([resultKey(item)]);
	for (const source of resultSources(item)) {
		keys.add(trackKey(source.provider, source.source_id));
	}
	if (selectedSource) keys.add(trackKey(selectedSource.provider, selectedSource.source_id));
	const current = snapshot?.current_playback;
	if (current && keys.has(trackKey(current.provider, current.source_id))) return 'playing';
	const pending = snapshot?.pending_proposals ?? [];
	if (
		pending.some(
			(proposal) =>
				Boolean(proposal.provider) &&
				Boolean(proposal.source_id) &&
				keys.has(trackKey(proposal.provider, proposal.source_id))
		)
	) {
		return 'queued';
	}
	if (submittingKey && keys.has(submittingKey)) return 'submitting';
	return 'idle';
}

/** Client-side page merge: ignores repeated merge keys and primary/source identities. */
export function mergeSearchResultPages(
	existing: MusicSearchResult[],
	incoming: MusicSearchResult[]
): { items: MusicSearchResult[]; added: number } {
	const seenMerge = new Set<string>();
	const seenSources = new Set<string>();
	const items = [...existing];
	for (const item of existing) {
		seenMerge.add(resultIdentity(item));
		seenSources.add(resultKey(item));
		for (const source of resultSources(item)) {
			seenSources.add(trackKey(source.provider, source.source_id));
		}
	}
	let added = 0;
	for (const item of incoming) {
		const identity = resultIdentity(item);
		const primaryKey = resultKey(item);
		if (seenMerge.has(identity) || seenSources.has(primaryKey)) continue;
		seenMerge.add(identity);
		seenSources.add(primaryKey);
		for (const source of resultSources(item)) {
			seenSources.add(trackKey(source.provider, source.source_id));
		}
		items.push(item);
		added += 1;
	}
	return { items, added };
}

export function normalizeSuggestions(raw: unknown): SearchSuggestion[] {
	let list: unknown = raw;
	if (raw && !Array.isArray(raw) && typeof raw === 'object' && 'suggestions' in raw) {
		list = (raw as { suggestions?: unknown }).suggestions;
	}
	if (!Array.isArray(list)) return [];
	const suggestions: SearchSuggestion[] = [];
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

function normalizeSuggestionEntry(entry: unknown): SearchSuggestion | null {
	if (typeof entry === 'string') {
		const text = entry.trim();
		if (!text) return null;
		return { kind: 'query', text, cached: false, local: false };
	}
	if (!entry || typeof entry !== 'object') return null;
	const record = entry as Record<string, unknown>;
	const rawKind = typeof record.kind === 'string' ? record.kind.trim().toLowerCase() : '';
	const artistText = cleanArtist(record.artist);
	const text =
		typeof record.text === 'string' && record.text.trim() ? record.text.trim() : (artistText ?? '');
	if (!text) return null;
	const kind: SearchSuggestion['kind'] =
		rawKind === 'artist'
			? 'artist'
			: rawKind === 'query'
				? 'query'
				: artistText
					? 'artist'
					: 'query';
	const provider =
		typeof record.provider === 'string' && record.provider.trim()
			? record.provider.trim()
			: undefined;
	const iconUrl =
		typeof record.icon_url === 'string' && record.icon_url.trim() ? record.icon_url.trim() : null;
	return {
		kind,
		text,
		artist: kind === 'artist' ? (artistText ?? text) : (artistText ?? undefined),
		provider,
		icon_url: iconUrl,
		cached: Boolean(record.cached),
		local: Boolean(record.local)
	};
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
		const cursorMatch = /\bcursor_expired\b/.test(trimmed);
		if (cursorMatch) return 'cursor_expired';
		const artistMatch = /\binvalid_artist\b/.test(trimmed);
		if (artistMatch) return 'invalid_artist';
		const qualityMatch = /\binvalid_quality_batch\b/.test(trimmed);
		if (qualityMatch) return 'invalid_quality_batch';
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

export function isRenderableQuality(
	quality: QualityInfo | null | undefined
): quality is QualityInfo {
	if (!quality) return false;
	const tier = quality.tier ?? 'unknown';
	if (tier !== 'unknown') return true;
	return Boolean(
		cleanText(quality.codec) ||
		cleanText(quality.container) ||
		(typeof quality.bitrate_kbps === 'number' &&
			Number.isFinite(quality.bitrate_kbps) &&
			quality.bitrate_kbps > 0) ||
		cleanText(quality.protocol)
	);
}

function qualityRank(quality: QualityInfo): number {
	const tier = quality.tier ?? 'unknown';
	const tierScore = QUALITY_TIER_RANK[tier] ?? 0;
	const bitrate =
		typeof quality.bitrate_kbps === 'number' && Number.isFinite(quality.bitrate_kbps)
			? Math.max(0, quality.bitrate_kbps)
			: 0;
	return tierScore * 1_000_000 + bitrate;
}

export function bestQualityFromList(
	qualities: Array<QualityInfo | null | undefined>
): QualityInfo | null {
	let best: QualityInfo | null = null;
	let bestScore = -1;
	for (const quality of qualities) {
		if (!isRenderableQuality(quality)) continue;
		const score = qualityRank(quality);
		if (score > bestScore) {
			best = quality;
			bestScore = score;
		}
	}
	return best;
}

/** Best known quality across hints, merged sources and the frontend lazy resolution cache. */
export function bestQualityForResult(
	item: MusicSearchResult,
	cache?: Record<string, QualityInfo> | null
): QualityInfo | null {
	const candidates: Array<QualityInfo | null | undefined> = [item.quality];
	const sources = resultSources(item);
	for (const source of sources) {
		candidates.push(source.quality);
		if (cache) candidates.push(cache[trackKey(source.provider, source.source_id)]);
	}
	if (cache) candidates.push(cache[resultKey(item)]);
	return bestQualityFromList(candidates);
}

function prettyAudioToken(value: string): string {
	const cleaned = value.trim();
	if (!cleaned) return '';
	const lower = cleaned.toLowerCase();
	return PROVIDER_TOKEN_LABELS[lower] ?? cleaned;
}

/**
 * Formats structured quality metadata into a localized message descriptor.
 * Returns null when no structured quality is known (never invents a label).
 */
export function qualityLabelDescriptor(
	quality: QualityInfo | null | undefined
): QualityLabelDescriptor | null {
	if (!isRenderableQuality(quality)) return null;
	const codec = prettyAudioToken(cleanText(quality.codec));
	const container = prettyAudioToken(cleanText(quality.container));
	const protocol = prettyAudioToken(cleanText(quality.protocol));
	const hasBitrate =
		typeof quality.bitrate_kbps === 'number' &&
		Number.isFinite(quality.bitrate_kbps) &&
		quality.bitrate_kbps > 0;
	const bitrate = hasBitrate ? Math.round(quality.bitrate_kbps as number) : null;
	const tier = quality.tier ?? 'unknown';
	if (tier === 'lossless') {
		if (codec) return { key: 'quality.losslessCodec', params: { codec } };
		if (container) return { key: 'quality.losslessContainer', params: { container } };
		return { key: 'quality.lossless' };
	}
	if (protocol) {
		if (codec && bitrate != null) {
			return {
				key: 'quality.protocolCodecBitrate',
				params: { protocol, codec, bitrate }
			};
		}
		if (codec && container) {
			return {
				key: 'quality.protocolCodecContainer',
				params: { protocol, codec, container }
			};
		}
		if (codec) return { key: 'quality.protocolCodec', params: { protocol, codec } };
		if (container && bitrate != null) {
			return {
				key: 'quality.protocolContainerBitrate',
				params: { protocol, container, bitrate }
			};
		}
		if (container) {
			return { key: 'quality.protocolContainer', params: { protocol, container } };
		}
		if (bitrate != null) {
			return { key: 'quality.protocolBitrate', params: { protocol, bitrate } };
		}
		return { key: 'quality.protocol', params: { protocol } };
	}
	if (codec && bitrate != null && container) {
		return {
			key: 'quality.codecBitrateContainer',
			params: { codec, bitrate, container }
		};
	}
	if (codec && bitrate != null) {
		return { key: 'quality.codecBitrate', params: { codec, bitrate } };
	}
	if (codec && container) {
		return { key: 'quality.codecContainer', params: { codec, container } };
	}
	if (codec) return { key: 'quality.codec', params: { codec } };
	if (container && bitrate != null) {
		return { key: 'quality.containerBitrate', params: { container, bitrate } };
	}
	if (container) return { key: 'quality.container', params: { container } };
	if (bitrate != null) return { key: 'quality.bitrate', params: { bitrate } };
	return null;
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

/**
 * Groups visible results under album cards only when at least two rows share the same
 * non-empty normalized album name and primary artist. Preserves first-occurrence order
 * and the original relative order of tracks within each album.
 */
export function groupSearchResultRows(results: MusicSearchResult[]): SearchResultRow[] {
	const buckets = new Map<
		string,
		{ album: string; artist: string; year: number | null; items: MusicSearchResult[] }
	>();
	for (const item of results) {
		const album = cleanText(item.album);
		const artist = cleanArtist(item.artist) ?? cleanArtist(item.album_artist);
		if (!album || !artist) continue;
		const albumKey = normalizeAlbumKeyPart(album);
		const artistKey = normalizeAlbumKeyPart(artist);
		if (!albumKey || !artistKey) continue;
		const key = `${albumKey}|${artistKey}`;
		const bucket = buckets.get(key);
		if (bucket) {
			bucket.items.push(item);
			if (bucket.year == null && typeof item.year === 'number' && Number.isFinite(item.year)) {
				bucket.year = item.year;
			}
		} else {
			buckets.set(key, {
				album,
				artist,
				year: typeof item.year === 'number' && Number.isFinite(item.year) ? item.year : null,
				items: [item]
			});
		}
	}
	const groups = new Map<string, SearchResultRow>();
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
	const rows: SearchResultRow[] = [];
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

export const groupAlbums = groupSearchResultRows;

export function artistMonogram(name: string | null | undefined): string {
	const parts = cleanText(name).split(/\s+/).filter(Boolean);
	if (parts.length === 0) return '?';
	const first = Array.from(parts[0])[0] ?? '';
	const last = parts.length > 1 ? (Array.from(parts[parts.length - 1])[0] ?? '') : '';
	return `${first}${last}`.toUpperCase() || '?';
}
