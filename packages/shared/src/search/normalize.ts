import { prettyAudioToken } from '../format';
import { cleanArtist, cleanText, normalizeArtistFilter, safeSameOriginPath } from '../text';

export type SearchOrigin = 'cache' | 'folder';

export type QualityTier = 'lossless' | 'high' | 'medium' | 'low' | 'unknown';

export interface QualityInfoLike {
	tier?: QualityTier | string | null;
	codec?: string | null;
	container?: string | null;
	bitrate_kbps?: number | null;
	protocol?: string | null;
	sample_rate_hz?: number | null;
	bit_depth?: number | null;
	channels?: number | null;
}

export const QUALITY_LEVELS = ['red', 'orange', 'yellow', 'green', 'unknown'] as const;

export type QualityLevel = (typeof QUALITY_LEVELS)[number];
export type QualityColorLevel = QualityLevel;

export const QUALITY_BIT_DEPTH_MIN = 1;
export const QUALITY_BIT_DEPTH_MAX = 64;
export const QUALITY_CHANNELS_MIN = 1;
export const QUALITY_CHANNELS_MAX = 32;
export const QUALITY_SAMPLE_RATE_MIN_HZ = 1;
export const QUALITY_SAMPLE_RATE_MAX_HZ = 1_000_000;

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

function normalizedQualityToken(value: unknown): string {
	return cleanText(value).toLowerCase();
}

function validBitrateKbps(value: unknown): number | null {
	if (typeof value !== 'number' || !Number.isFinite(value)) return null;
	const rounded = Math.round(value);
	return rounded >= 1 && rounded <= 10000 ? rounded : null;
}

function validBitDepth(value: unknown): number | null {
	if (typeof value !== 'number' || !Number.isFinite(value)) return null;
	const rounded = Math.round(value);
	return rounded >= QUALITY_BIT_DEPTH_MIN && rounded <= QUALITY_BIT_DEPTH_MAX ? rounded : null;
}

function validChannels(value: unknown): number | null {
	if (typeof value !== 'number' || !Number.isFinite(value)) return null;
	const rounded = Math.round(value);
	return rounded >= QUALITY_CHANNELS_MIN && rounded <= QUALITY_CHANNELS_MAX ? rounded : null;
}

function validSampleRateHz(value: unknown): number | null {
	if (typeof value !== 'number' || !Number.isFinite(value)) return null;
	const rounded = Math.round(value);
	return rounded >= QUALITY_SAMPLE_RATE_MIN_HZ && rounded <= QUALITY_SAMPLE_RATE_MAX_HZ
		? rounded
		: null;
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
	const bitrate = validBitrateKbps(record.bitrate_kbps);
	const bitDepth = validBitDepth(record.bit_depth);
	const channels = validChannels(record.channels);
	const sampleRate = validSampleRateHz(record.sample_rate_hz);
	if (
		tier === 'unknown' &&
		!codec &&
		!container &&
		!bitrate &&
		!protocol &&
		!bitDepth &&
		!channels &&
		!sampleRate
	) {
		return null;
	}
	return {
		tier,
		codec,
		container,
		bitrate_kbps: bitrate,
		protocol,
		sample_rate_hz: sampleRate,
		bit_depth: bitDepth,
		channels
	};
}

const LOSSLESS_QUALITY_TOKENS = new Set([
	'flac',
	'alac',
	'wav',
	'wave',
	'aiff',
	'aif',
	'pcm',
	'lpcm',
	'dsd',
	'dsf',
	'ape',
	'wv'
]);

function qualityTokens(quality: QualityInfoLike): string[] {
	const combined = `${normalizedQualityToken(quality.codec)} ${normalizedQualityToken(quality.container)}`;
	return combined.split(/[^a-z0-9]+/).filter(Boolean);
}

function isLosslessQuality(quality: QualityInfoLike): boolean {
	if (normalizedQualityToken(quality.tier) === 'lossless') return true;
	return qualityTokens(quality).some((token) => LOSSLESS_QUALITY_TOKENS.has(token));
}

function hasLossyFormat(quality: QualityInfoLike): boolean {
	const combined = `${normalizedQualityToken(quality.codec)} ${normalizedQualityToken(quality.container)}`;
	return /\b(?:opus|vorbis|aac|mp3|mpeg|m4a|mp4|ogg|webm)\b/.test(combined);
}

/**
 * Efficiency factor represents the relative bitrate needed by a lossy codec compared with AAC.
 * The effective bitrate is `bitrate / factor`, so efficient codecs (Opus/Vorbis) reach the same
 * colour threshold at a lower nominal bitrate and less efficient codecs (MP3) need more.
 */
function lossyEfficiencyFactor(quality: QualityInfoLike): number {
	const codec = normalizedQualityToken(quality.codec);
	const container = normalizedQualityToken(quality.container);
	const token = codec || container;
	if (/opus|vorbis/.test(token)) return 0.8;
	if (/mp3|mpeg/.test(token)) return 1.15;
	if (/aac|m4a|mp4/.test(token)) return 1;
	return 1;
}

function hasHiResDetails(quality: QualityInfoLike): boolean {
	const bitDepth = validBitDepth(quality.bit_depth);
	if (bitDepth != null && bitDepth >= 16) return true;
	const sampleRate = validSampleRateHz(quality.sample_rate_hz);
	return sampleRate != null && sampleRate >= 48000;
}

/**
 * Deterministic red → orange → yellow → green scale with a neutral unknown fallback.
 * Lossless formats and hi-res metadata are green; lossy codecs are weighted by efficiency and
 * mapped from effective bitrate thresholds (160/128/80 kbps).
 */
export function qualityLevel(quality: QualityInfoLike | null | undefined): QualityLevel {
	if (!quality) return 'unknown';
	const tier = normalizedQualityToken(quality.tier) || 'unknown';
	if (tier === 'lossless' || isLosslessQuality(quality)) return 'green';
	const lossy = hasLossyFormat(quality);
	if (hasHiResDetails(quality) && !lossy) return 'green';
	const bitrate =
		typeof quality.bitrate_kbps === 'number' &&
		Number.isFinite(quality.bitrate_kbps) &&
		quality.bitrate_kbps > 0
			? quality.bitrate_kbps
			: null;
	if (bitrate != null) {
		const effective = Math.round((bitrate / lossyEfficiencyFactor(quality)) * 1000) / 1000;
		if (effective >= 160) return 'green';
		if (effective >= 128) return 'yellow';
		if (effective >= 80) return 'orange';
		return 'red';
	}
	if (tier === 'high') return 'green';
	if (tier === 'medium') return 'yellow';
	if (tier === 'low') return 'orange';
	if (lossy) return 'yellow';
	return 'unknown';
}

const QUALITY_COLOR_CLASSES: Record<QualityLevel, string> = {
	red: 'border-rose-400/40 bg-rose-500/15 text-rose-100',
	orange: 'border-orange-400/40 bg-orange-500/15 text-orange-100',
	yellow: 'border-amber-400/40 bg-amber-500/15 text-amber-100',
	green: 'border-emerald-400/40 bg-emerald-500/15 text-emerald-100',
	unknown: 'border-white/10 bg-white/[0.05] text-white/65'
};

function isQualityLevel(value: unknown): value is QualityLevel {
	return typeof value === 'string' && (QUALITY_LEVELS as readonly string[]).includes(value);
}

/** Tailwind classes for a quality level or quality info object. */
export function qualityColorClass(
	qualityOrLevel: QualityInfoLike | QualityLevel | null | undefined
): string {
	const level = isQualityLevel(qualityOrLevel)
		? qualityOrLevel
		: qualityLevel(qualityOrLevel as QualityInfoLike | null | undefined);
	return QUALITY_COLOR_CLASSES[level];
}

export function qualityLevelLabel(
	value: QualityInfoLike | QualityLevel | null | undefined
): string {
	const level = isQualityLevel(value) ? value : qualityLevel(value);
	switch (level) {
		case 'green':
			return 'High quality';
		case 'yellow':
			return 'Good quality';
		case 'orange':
			return 'Low quality';
		case 'red':
			return 'Very low quality';
		default:
			return 'Unknown quality';
	}
}

export function qualityLevelDescription(
	value: QualityInfoLike | QualityLevel | null | undefined
): string {
	const level = isQualityLevel(value) ? value : qualityLevel(value);
	switch (level) {
		case 'green':
			return 'Lossless or high-bitrate audio';
		case 'yellow':
			return 'Solid streaming audio quality';
		case 'orange':
			return 'Lower-bitrate audio';
		case 'red':
			return 'Very low-bitrate audio';
		default:
			return 'Audio quality information is unavailable';
	}
}

/** Formats a sample rate in Hz as a compact kHz label (`96000` → `96 kHz`). */
export function formatSampleRateHz(sampleRateHz: number | null | undefined): string {
	const value = validSampleRateHz(sampleRateHz);
	if (value == null) return '';
	if (value < 1000) return `${value} Hz`;
	const khz = Number((value / 1000).toFixed(3));
	return `${khz} kHz`;
}

export function qualityLabel(quality: QualityInfoLike | null | undefined): string {
	if (!quality) return '';
	const tier = normalizedQualityToken(quality.tier) || 'unknown';
	const codec = prettyAudioToken(cleanText(quality.codec));
	const container = prettyAudioToken(cleanText(quality.container));
	const protocol = cleanText(quality.protocol).toUpperCase();
	const bitrate = validBitrateKbps(quality.bitrate_kbps);
	const bitDepth = validBitDepth(quality.bit_depth);
	const sampleRate = validSampleRateHz(quality.sample_rate_hz);
	let format = '';
	if (tier === 'lossless' || isLosslessQuality(quality)) {
		if (codec.toLowerCase() === 'pcm' && container) format = container;
		else format = codec || container || 'Lossless';
	} else {
		format = codec || container;
	}
	const parts: string[] = [];
	if (format) parts.push(format);
	if (bitrate != null && (tier !== 'lossless' || (bitDepth == null && sampleRate == null))) {
		parts.push(`${bitrate} kbps`);
	}
	if (bitDepth != null) parts.push(`${bitDepth}-bit`);
	if (sampleRate != null) parts.push(formatSampleRateHz(sampleRate));
	if (
		codec &&
		container &&
		codec.toLowerCase() !== container.toLowerCase() &&
		(container.toLowerCase() === 'm4a' || container.toLowerCase() === 'mp4') &&
		format.toLowerCase() !== container.toLowerCase()
	) {
		parts.push(container);
	}
	if (parts.length === 0) {
		if (tier === 'high') return 'High quality';
		if (tier === 'medium') return 'Medium quality';
		if (tier === 'low') return 'Low quality';
		return '';
	}
	let label = parts.join(' · ');
	if (protocol === 'HLS' || protocol === 'M3U8') label = `HLS ${label}`;
	else if (protocol === 'DASH') label = `DASH ${label}`;
	return label;
}

/** Accessible quality description combining the rendered label and deterministically derived level. */
export function qualityDescription(quality: QualityInfoLike | null | undefined): string {
	const label = qualityLabel(quality);
	if (!label) return '';
	const description = qualityLevelDescription(quality);
	return description ? `${label} · ${description}` : label;
}

export function bestQualityFromList(
	qualities: Array<QualityInfoLike | null | undefined>
): QualityInfoLike | null {
	const rank: Record<string, number> = { lossless: 4, high: 3, medium: 2, low: 1, unknown: 0 };
	let best: QualityInfoLike | null = null;
	let bestScore: number[] | null = null;
	for (const quality of qualities) {
		if (!quality) continue;
		const tierScore = rank[quality.tier ?? 'unknown'] ?? 0;
		const bitrate =
			typeof quality.bitrate_kbps === 'number' && Number.isFinite(quality.bitrate_kbps)
				? Math.max(0, quality.bitrate_kbps)
				: 0;
		const bitDepth = validBitDepth(quality.bit_depth) ?? 0;
		const sampleRate = validSampleRateHz(quality.sample_rate_hz) ?? 0;
		const channels = validChannels(quality.channels) ?? 0;
		if (
			tierScore === 0 &&
			bitrate === 0 &&
			bitDepth === 0 &&
			sampleRate === 0 &&
			channels === 0 &&
			!cleanText(quality.codec) &&
			!cleanText(quality.container) &&
			!cleanText(quality.protocol)
		) {
			continue;
		}
		const score = [tierScore, bitDepth, sampleRate, bitrate, channels];
		if (bestScore == null || compareScores(score, bestScore) > 0) {
			best = quality;
			bestScore = score;
		}
	}
	return best;
}

function compareScores(left: number[], right: number[]): number {
	for (let index = 0; index < Math.max(left.length, right.length); index += 1) {
		const delta = (left[index] ?? 0) - (right[index] ?? 0);
		if (delta !== 0) return delta;
	}
	return 0;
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
