import {
	bestQualityFromList as sharedBestQualityFromList,
	cleanText,
	groupSearchResultRows as sharedGroupSearchResultRows,
	mergeSearchResultPages as sharedMergeSearchResultPages,
	normalizeSuggestions as sharedNormalizeSuggestions,
	prettyAudioToken,
	resultBadgeState as sharedResultBadgeState,
	resultIdentity as sharedResultIdentity,
	resultKey as sharedResultKey,
	resultMatchesProvider as sharedResultMatchesProvider,
	resultSources as sharedResultSources,
	selectSourceForResult as sharedSelectSourceForResult,
	trackKey
} from '@party-player/shared';
import type {
	MusicSearchResult,
	PartySnapshot,
	QualityInfo,
	SearchOrigin,
	SearchSuggestion,
	SearchSource
} from './api';
import type { MessageKey } from './i18n';

export {
	artistMonogram,
	cleanArtist,
	isCursorExpiredError,
	normalizeArtistFilter,
	structuredErrorCode
} from '@party-player/shared';

export { cleanText, trackKey };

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

/** Defensive client identity wrapper preserving the Master API types. */
export function resultKey(item: Pick<MusicSearchResult, 'provider' | 'source_id'>): string {
	return sharedResultKey(item);
}

/** Defensive client identity: backend merge key when present, else provider:source_id. */
export function resultIdentity(item: MusicSearchResult): string {
	return sharedResultIdentity(item);
}

/** Merged source references, falling back to a synthesized primary source ref. */
export function resultSources(item: MusicSearchResult): SearchSource[] {
	return sharedResultSources(item) as unknown as SearchSource[];
}

/** Resolves the selected source ref for a result, defaulting to the deterministic primary. */
export function selectSourceForResult(
	item: MusicSearchResult,
	selectedKey?: string | null
): SearchSource {
	return sharedSelectSourceForResult(item, selectedKey) as unknown as SearchSource;
}

/** Provider filter matches the primary source or any merged source. */
export function resultMatchesProvider(item: MusicSearchResult, provider: string): boolean {
	return sharedResultMatchesProvider(item, provider);
}

export function resultBadgeState(
	item: MusicSearchResult,
	selectedSource?: SearchSource | null
): { cached: boolean; local: boolean; origin: SearchOrigin | null } {
	return sharedResultBadgeState(item, selectedSource) as unknown as {
		cached: boolean;
		local: boolean;
		origin: SearchOrigin | null;
	};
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

/** Client-side page merge: shared dedupe by merge key, source identity and metadata. */
export function mergeSearchResultPages(
	existing: MusicSearchResult[],
	incoming: MusicSearchResult[]
): { items: MusicSearchResult[]; added: number } {
	return sharedMergeSearchResultPages(existing, incoming);
}

export function normalizeSuggestions(raw: unknown): SearchSuggestion[] {
	return sharedNormalizeSuggestions(raw);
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

export function bestQualityFromList(
	qualities: Array<QualityInfo | null | undefined>
): QualityInfo | null {
	return sharedBestQualityFromList(qualities) as unknown as QualityInfo | null;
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

/**
 * Groups visible results under album cards only when at least two rows share the same
 * non-empty normalized album name and primary artist. Preserves first-occurrence order
 * and the original relative order of tracks within each album.
 */
export function groupSearchResultRows(results: MusicSearchResult[]): SearchResultRow[] {
	return sharedGroupSearchResultRows(results) as unknown as SearchResultRow[];
}

export const groupAlbums = groupSearchResultRows;
