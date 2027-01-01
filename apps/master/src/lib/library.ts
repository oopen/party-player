import { likeCount as sharedLikeCount } from '@party-player/shared';
import type {
	AppSettings,
	QualityInfo,
	CacheClearScope,
	CollectionFolder,
	CollectionMetadataDelta,
	CollectionPage,
	CollectionSnapshot,
	CollectionSummary,
	CollectionTrack,
	NotificationPreferences,
	PartySnapshot,
	PendingProposalView,
	SearchSuggestion
} from './api';

export { formatBytes as formatByteSize } from '@party-player/shared';

/**
 * Pure helpers for the spec 022 library, host identity, auto-fill and storage
 * surfaces. Kept free of Svelte/Tauri runtime dependencies so the Master UI can
 * fall back cleanly when an older backend omits optional commands or fields.
 */

export const COLLECTION_PAGE_SIZE = 100;
export const MAX_COLLECTION_FILTER_OPTIONS = 300;
export const HOST_NAME_MAX_CHARS = 32;
export const HOST_LABEL_MAX_CHARS = 24;

export type CollectionSortValue =
	'title' | 'artist' | 'album' | 'duration' | 'bpm' | 'year' | 'recent' | 'likes';

export interface CollectionFilterValues {
	query: string;
	origin: string;
	likedOnly: boolean;
	style: string;
	artist: string;
	album: string;
	genre: string;
	format: string;
	yearFrom: number | null;
	yearTo: number | null;
	sort: string;
}

export interface CollectionTagOptions {
	styles: string[];
	artists: string[];
	albums: string[];
	genres: string[];
	formats: string[];
	years: number[];
}

export interface NormalizedCollectionPage extends CollectionPage {
	has_more: boolean;
	next_offset: number | null;
}

function objectRecord(value: unknown): Record<string, unknown> | null {
	return value && typeof value === 'object' && !Array.isArray(value)
		? (value as Record<string, unknown>)
		: null;
}

function cleanString(value: unknown): string {
	return typeof value === 'string' ? value.trim() : '';
}

function nullableString(value: unknown): string | null {
	if (typeof value !== 'string') return null;
	const clean = value.replace(/[\u0000-\u001f\u007f]/g, ' ').trim();
	return clean || null;
}

function finiteNumber(value: unknown): number | null {
	if (typeof value === 'number' && Number.isFinite(value)) return value;
	if (typeof value === 'string' && value.trim()) {
		const parsed = Number(value);
		if (Number.isFinite(parsed)) return parsed;
	}
	return null;
}

function booleanValue(value: unknown): boolean | undefined {
	return typeof value === 'boolean' ? value : undefined;
}

function firstString(...values: unknown[]): string | null {
	for (const value of values) {
		const clean = nullableString(value);
		if (clean) return clean;
	}
	return null;
}

function firstNumber(...values: unknown[]): number | null {
	for (const value of values) {
		const parsed = finiteNumber(value);
		if (parsed != null) return parsed;
	}
	return null;
}

function firstBoolean(...values: unknown[]): boolean | null {
	for (const value of values) {
		if (typeof value === 'boolean') return value;
	}
	return null;
}

// ---------------------------------------------------------------------------
// Collection tracks, tags, liked state and formatting
// ---------------------------------------------------------------------------

export function normalizeCollectionTrack(raw: unknown): CollectionTrack | null {
	const record = objectRecord(raw);
	if (!record) return null;
	const provider = cleanString(record.provider) || 'local';
	const sourceId = cleanString(record.source_id) || cleanString(record.sourceId);
	const key = cleanString(record.key) || `${provider}:${sourceId}`;
	const title = cleanString(record.title) || cleanString(record.file_name) || 'Untitled';
	const origin = record.origin === 'cache' ? 'cache' : 'folder';
	const rawAnalysisState = cleanString(record.analysis_state);
	const analysisState =
		rawAnalysisState === 'unanalyzed' ||
		rawAnalysisState === 'analyzing' ||
		rawAnalysisState === 'done' ||
		rawAnalysisState === 'failed' ||
		rawAnalysisState === 'pending'
			? rawAnalysisState
			: 'unanalyzed';
	const styleTags = Array.isArray(record.style_tags)
		? record.style_tags.filter(
				(tag): tag is string => typeof tag === 'string' && tag.trim().length > 0
			)
		: [];
	const likeCount = firstNumber(record.like_count, record.likes);
	const liked = booleanValue(record.liked);
	const yearNumber = firstNumber(record.year);
	const trackNumber = firstNumber(record.track_number);
	const discNumber = firstNumber(record.disc_number);
	return {
		key,
		provider,
		source_id: sourceId,
		title,
		artist: nullableString(record.artist),
		duration_secs: firstNumber(record.duration_secs),
		cached: Boolean(record.cached),
		origin,
		folder_id: nullableString(record.folder_id),
		folder_name: nullableString(record.folder_name),
		file_name: nullableString(record.file_name),
		added_at_secs: firstNumber(record.added_at_secs),
		file_size: firstNumber(record.file_size),
		analysis_state: analysisState,
		analysis_stage: nullableString(record.analysis_stage),
		analysis_progress: firstNumber(record.analysis_progress),
		analysis_error: nullableString(record.analysis_error),
		analysis_source: cleanString(record.analysis_source),
		bpm: firstNumber(record.bpm),
		bpm_raw: firstNumber(record.bpm_raw),
		bpm_confidence: firstNumber(record.bpm_confidence),
		musical_key: nullableString(record.musical_key),
		key_camelot: nullableString(record.key_camelot),
		intro_energy: firstNumber(record.intro_energy),
		outro_energy: firstNumber(record.outro_energy),
		vocal_score: firstNumber(record.vocal_score),
		rms_dbfs: firstNumber(record.rms_dbfs),
		peak_dbfs: firstNumber(record.peak_dbfs),
		style_tags: styleTags,
		confidence: firstNumber(record.confidence) ?? 0,
		analyzed_at_secs: firstNumber(record.analyzed_at_secs),
		album: nullableString(record.album),
		album_artist: nullableString(record.album_artist),
		genre: nullableString(record.genre),
		year:
			yearNumber != null && yearNumber >= 1000 && yearNumber <= 2999
				? Math.floor(yearNumber)
				: null,
		track_number: trackNumber != null && trackNumber > 0 ? Math.floor(trackNumber) : null,
		disc_number: discNumber != null && discNumber > 0 ? Math.floor(discNumber) : null,
		liked,
		like_count: likeCount != null && likeCount >= 0 ? Math.floor(likeCount) : undefined,
		format: nullableString(record.format),
		container_format: nullableString(record.container_format),
		codec: nullableString(record.codec),
		waveform_available: booleanValue(record.waveform_available),
		metadata_probed: booleanValue(record.metadata_probed) ?? booleanValue(record.metadataProbed)
	};
}

export function normalizeCollectionPage(
	raw: unknown,
	fallbackOffset = 0
): NormalizedCollectionPage {
	const record = objectRecord(raw);
	let rawItems: unknown[] = [];
	let rawTotal: number | null = null;
	let rawRevision: number | null = null;
	let rawHasMore: boolean | null = null;
	let rawNextOffset: number | null = null;
	if (Array.isArray(raw)) {
		rawItems = raw;
	} else if (record) {
		for (const candidate of [record.items, record.tracks, record.results, record.rows]) {
			if (Array.isArray(candidate)) {
				rawItems = candidate;
				break;
			}
		}
		rawTotal = firstNumber(record.total, record.total_count, record.count, record.total_tracks);
		rawRevision = firstNumber(record.revision);
		if (typeof record.has_more === 'boolean') rawHasMore = record.has_more;
		rawNextOffset = firstNumber(record.next_offset, record.nextOffset);
	}
	const items = rawItems
		.map((item) => normalizeCollectionTrack(item))
		.filter((item): item is CollectionTrack => item !== null);
	const total = rawTotal != null && rawTotal >= 0 ? Math.floor(rawTotal) : items.length;
	const nextOffset =
		rawNextOffset != null && rawNextOffset >= 0
			? Math.floor(rawNextOffset)
			: fallbackOffset + items.length;
	const hasMore =
		rawHasMore != null ? rawHasMore : rawNextOffset != null ? items.length > 0 : nextOffset < total;
	return {
		items,
		total,
		revision: rawRevision,
		has_more: hasMore && items.length > 0,
		next_offset: hasMore ? nextOffset : null
	};
}

export function mergeCollectionPageItems(
	existing: readonly CollectionTrack[],
	incoming: readonly CollectionTrack[]
): CollectionTrack[] {
	const merged = new Map<string, CollectionTrack>();
	for (const track of existing) merged.set(track.key, track);
	for (const track of incoming) merged.set(track.key, track);
	return [...merged.values()];
}

export function mergeCollectionSnapshot(
	previous: CollectionSnapshot | null | undefined,
	incoming: CollectionSnapshot | null | undefined
): CollectionSnapshot | null {
	if (!incoming && !previous) return null;
	const base: CollectionSnapshot = previous ?? {
		folders: [],
		tracks: [],
		pending_count: 0,
		analyzing_count: 0
	};
	if (!incoming) return base;
	const rawIncoming = incoming as unknown as Record<string, unknown>;
	const merged = { ...base, ...rawIncoming } as CollectionSnapshot;
	merged.folders = Array.isArray(rawIncoming.folders) ? incoming.folders : base.folders;
	merged.tracks = Array.isArray(rawIncoming.tracks) ? incoming.tracks : base.tracks;
	if (
		typeof rawIncoming.tracks === 'number' &&
		Number.isFinite(rawIncoming.tracks) &&
		rawIncoming.tracks >= 0
	) {
		merged.total_tracks = Math.floor(rawIncoming.tracks);
	}
	merged.pending_count =
		typeof rawIncoming.pending_count === 'number' ? rawIncoming.pending_count : base.pending_count;
	merged.analyzing_count =
		typeof rawIncoming.analyzing_count === 'number'
			? rawIncoming.analyzing_count
			: base.analyzing_count;
	for (const key of [
		'unanalyzed_count',
		'metadata_probed_count',
		'metadata_pending_count'
	] as const) {
		const incomingCount = nonNegativeCount(rawIncoming[key]);
		if (incomingCount != null) {
			merged[key] = incomingCount;
		} else {
			const previousCount = nonNegativeCount(base[key]);
			if (previousCount != null) merged[key] = previousCount;
			else delete merged[key];
		}
	}
	return merged;
}

/** Merges lightweight collection progress without replacing the heavy tracks array. */
export function mergeCollectionSummary(
	previous: CollectionSnapshot | null | undefined,
	summary: CollectionSummary | null | undefined
): CollectionSnapshot | null {
	if (!summary) return previous ?? null;
	if (!previous) {
		return {
			folders: Array.isArray(summary.folders) ? summary.folders : [],
			tracks: [],
			pending_count: summary.pending_count,
			analyzing_count: summary.analyzing_count,
			revision: summary.revision,
			unanalyzed_count: summary.unanalyzed_count,
			metadata_probed_count: summary.metadata_probed_count,
			metadata_pending_count: summary.metadata_pending_count
		};
	}
	const merged: CollectionSnapshot = {
		...previous,
		folders: Array.isArray(summary.folders) ? summary.folders : previous.folders,
		pending_count: summary.pending_count,
		analyzing_count: summary.analyzing_count,
		revision: summary.revision ?? previous.revision
	};
	for (const key of [
		'unanalyzed_count',
		'metadata_probed_count',
		'metadata_pending_count'
	] as const) {
		const incomingCount = nonNegativeCount(summary[key]);
		if (incomingCount != null) merged[key] = incomingCount;
	}
	return merged;
}

/** Merges changed track rows by key, keeping existing order and appending new rows. */
export function mergeCollectionTrackUpdates(
	existing: readonly CollectionTrack[],
	updates: readonly CollectionTrack[],
	options: { appendMissing?: boolean } = {}
): CollectionTrack[] {
	if (updates.length === 0) return existing as CollectionTrack[];
	const byKey = new Map<string, CollectionTrack>();
	for (const track of updates) byKey.set(track.key, track);
	if (byKey.size === 0) return existing as CollectionTrack[];
	const seen = new Set<string>();
	let matched = false;
	const merged = existing.map((track) => {
		const update = byKey.get(track.key);
		if (!update) return track;
		matched = true;
		seen.add(track.key);
		return update;
	});
	if (options.appendMissing === false) {
		return matched ? merged : (existing as CollectionTrack[]);
	}
	for (const [key, track] of byKey) {
		if (!seen.has(key)) merged.push(track);
	}
	return merged;
}

export function isStaleCollectionRevision(revision: unknown, currentRevision: number): boolean {
	return typeof revision === 'number' && Number.isFinite(revision) && revision < currentRevision;
}

export function advanceCollectionRevision(revision: unknown, currentRevision: number): number {
	return typeof revision === 'number' && Number.isFinite(revision) && revision > currentRevision
		? revision
		: currentRevision;
}

export function collectionMetadataDeltaTracks(
	delta: CollectionMetadataDelta | null | undefined
): CollectionTrack[] {
	return delta && Array.isArray(delta.tracks) ? delta.tracks : [];
}

export function mergeSortedFilterOptions(
	primary: readonly string[],
	fallback: readonly string[],
	limit = MAX_COLLECTION_FILTER_OPTIONS
): string[] {
	const byKey = new Map<string, string>();
	for (const raw of [...primary, ...fallback]) {
		const clean = raw.trim();
		if (!clean) continue;
		const key = clean.toLocaleLowerCase();
		if (!byKey.has(key)) byKey.set(key, clean);
	}
	return [...byKey.values()]
		.sort((left, right) => left.localeCompare(right, undefined, { sensitivity: 'base' }))
		.slice(0, limit);
}

export function trackLiked(track: Pick<CollectionTrack, 'liked' | 'like_count'>): boolean {
	if (typeof track.liked === 'boolean') return track.liked;
	return typeof track.like_count === 'number' && track.like_count > 0;
}

export function trackLikeCount(track: Pick<CollectionTrack, 'like_count'>): number {
	return sharedLikeCount(track);
}

export function trackYear(track: Pick<CollectionTrack, 'year'>): number | null {
	if (typeof track.year !== 'number' || !Number.isFinite(track.year)) return null;
	const year = Math.floor(track.year);
	return year >= 1000 && year <= 2999 ? year : null;
}

function extensionFromFileName(fileName: string | null | undefined): string | null {
	if (!fileName) return null;
	const base = fileName.trim().toLowerCase();
	const dot = base.lastIndexOf('.');
	if (dot <= 0 || dot === base.length - 1) return null;
	const ext = base.slice(dot + 1).replace(/[^a-z0-9]/g, '');
	return ext || null;
}

const FORMAT_DISPLAY: Record<string, string> = {
	mp3: 'MP3',
	mpeg: 'MP3',
	flac: 'FLAC',
	aac: 'AAC',
	m4a: 'M4A',
	m4b: 'M4B',
	mp4: 'MP4',
	alac: 'ALAC',
	wav: 'WAV',
	wave: 'WAV',
	caf: 'CAF',
	ogg: 'OGG',
	oga: 'OGA',
	opus: 'OPUS',
	vorbis: 'Vorbis',
	webm: 'WebM',
	mkv: 'MKV',
	pcm: 'PCM'
};

function prettyFormat(raw: string | null | undefined): string | null {
	if (!raw) return null;
	const clean = raw
		.trim()
		.replace(/^audio\//i, '')
		.split(/[;,/]/)[0]
		?.trim()
		.toLowerCase();
	if (!clean) return null;
	return FORMAT_DISPLAY[clean] ?? (clean.length <= 12 ? clean.toUpperCase() : clean);
}

/**
 * Best-effort local format label from the backend `format`/container/codec
 * hints, falling back to the file extension for folder tracks.
 */
export function trackFormatLabel(track: CollectionTrack): string | null {
	return (
		prettyFormat(track.format) ??
		prettyFormat(track.container_format) ??
		prettyFormat(track.codec) ??
		prettyFormat(extensionFromFileName(track.file_name))
	);
}

function trackFormatTokens(track: CollectionTrack): Set<string> {
	const tokens = new Set<string>();
	for (const raw of [track.format, track.container_format, track.codec]) {
		const clean = raw?.trim().toLowerCase();
		if (!clean) continue;
		tokens.add(clean);
		tokens.add(
			clean
				.replace(/^audio\//, '')
				.split(/[;,/]/)[0]
				?.trim() ?? ''
		);
	}
	const ext = extensionFromFileName(track.file_name);
	if (ext) tokens.add(ext);
	if (tokens.has('mpeg')) tokens.add('mp3');
	if (tokens.has('wave')) tokens.add('wav');
	if (tokens.has('vorbis')) tokens.add('ogg');
	if (tokens.has('oga')) tokens.add('ogg');
	tokens.delete('');
	return tokens;
}

function trackMatchesFormat(track: CollectionTrack, format: string): boolean {
	const wanted = format.trim().toLowerCase();
	if (!wanted || wanted === 'all') return true;
	if (prettyFormat(track.format)?.toLowerCase() === wanted) return true;
	const tokens = trackFormatTokens(track);
	if (tokens.has(wanted)) return true;
	if (wanted === 'mp3' && tokens.has('mpeg')) return true;
	if (wanted === 'ogg' && (tokens.has('vorbis') || tokens.has('oga'))) return true;
	return false;
}

export function trackMetadataSummary(track: CollectionTrack): string {
	const bits: string[] = [];
	if (track.album) bits.push(track.album);
	if (track.album_artist && track.album_artist !== track.artist) bits.push(track.album_artist);
	const year = trackYear(track);
	if (year != null) bits.push(String(year));
	if (track.genre) bits.push(track.genre);
	const format = trackFormatLabel(track);
	if (format) bits.push(format);
	if (track.track_number != null) {
		bits.push(
			track.disc_number != null
				? `Disc ${track.disc_number} · Track ${track.track_number}`
				: `Track ${track.track_number}`
		);
	}
	return bits.join(' · ');
}

export function collectionTrackSearchText(track: CollectionTrack): string {
	const provider =
		track.provider === 'youtube'
			? 'youtube'
			: track.provider === 'soundcloud'
				? 'soundcloud'
				: track.provider === 'local'
					? 'local'
					: track.provider;
	const year = trackYear(track);
	return [
		track.title,
		track.artist ?? '',
		track.album ?? '',
		track.album_artist ?? '',
		track.genre ?? '',
		year != null ? String(year) : '',
		track.folder_name ?? '',
		track.file_name ?? '',
		provider,
		track.origin === 'cache' ? 'cached offline cache' : 'local folder',
		track.style_tags.join(' '),
		trackFormatLabel(track) ?? ''
	]
		.join(' ')
		.toLowerCase();
}

export function parseCollectionYear(value: unknown): number | null {
	const raw = typeof value === 'string' ? value.trim() : value;
	if (raw === '' || raw == null) return null;
	const parsed = typeof raw === 'number' ? raw : Number(raw);
	if (!Number.isFinite(parsed) || !Number.isInteger(parsed)) return null;
	return parsed >= 1000 && parsed <= 2999 ? parsed : null;
}

export function effectiveYearRange(
	yearFrom: number | null,
	yearTo: number | null
): { from: number | null; to: number | null } {
	if (yearFrom != null && yearTo != null && yearFrom > yearTo) {
		return { from: yearTo, to: yearFrom };
	}
	return { from: yearFrom, to: yearTo };
}

export function collectionTagOptions(tracks: readonly CollectionTrack[]): CollectionTagOptions {
	const styles = new Set<string>();
	const artists = new Set<string>();
	const albums = new Set<string>();
	const genres = new Set<string>();
	const formats = new Set<string>();
	const years = new Set<number>();
	for (const track of tracks) {
		for (const tag of track.style_tags) {
			const clean = tag.trim();
			if (clean) styles.add(clean);
		}
		const artist = track.artist?.trim();
		if (artist) artists.add(artist);
		const album = track.album?.trim();
		if (album) albums.add(album);
		const genre = track.genre?.trim();
		if (genre) genres.add(genre);
		const format = trackFormatLabel(track);
		if (format) formats.add(format);
		const year = trackYear(track);
		if (year != null) years.add(year);
	}
	const sortedStrings = (values: Set<string>) =>
		[...values]
			.sort((left, right) => left.localeCompare(right, undefined, { sensitivity: 'base' }))
			.slice(0, MAX_COLLECTION_FILTER_OPTIONS);
	return {
		styles: sortedStrings(styles),
		artists: sortedStrings(artists),
		albums: sortedStrings(albums),
		genres: sortedStrings(genres),
		formats: sortedStrings(formats),
		years: [...years].sort((left, right) => left - right)
	};
}

function compareTitles(left: CollectionTrack, right: CollectionTrack): number {
	return (
		left.title.localeCompare(right.title, undefined, { sensitivity: 'base' }) ||
		left.key.localeCompare(right.key)
	);
}

export function queryCollectionFallback(
	tracks: readonly CollectionTrack[],
	filters: CollectionFilterValues
): CollectionTrack[] {
	const terms = filters.query.trim().toLowerCase().split(/\s+/).filter(Boolean);
	const { from, to } = effectiveYearRange(filters.yearFrom, filters.yearTo);
	const matching = tracks.filter((track) => {
		if (filters.origin === 'cache' && track.origin !== 'cache') return false;
		if (filters.origin === 'folder' && track.origin !== 'folder') return false;
		if (filters.likedOnly && !trackLiked(track)) return false;
		if (filters.style !== 'all' && !track.style_tags.includes(filters.style)) return false;
		if (filters.artist !== 'all' && (track.artist?.trim() ?? '') !== filters.artist) return false;
		if (filters.album !== 'all' && (track.album?.trim() ?? '') !== filters.album) return false;
		if (filters.genre !== 'all' && (track.genre?.trim() ?? '') !== filters.genre) return false;
		if (filters.format !== 'all' && !trackMatchesFormat(track, filters.format)) return false;
		if (from != null || to != null) {
			const year = trackYear(track);
			if (year == null) return false;
			if (from != null && year < from) return false;
			if (to != null && year > to) return false;
		}
		if (terms.length > 0) {
			const haystack = collectionTrackSearchText(track);
			if (!terms.every((term) => haystack.includes(term))) return false;
		}
		return true;
	});
	const sorted = [...matching];
	switch (filters.sort) {
		case 'artist':
			sorted.sort(
				(left, right) =>
					(left.artist ?? '~').localeCompare(right.artist ?? '~', undefined, {
						sensitivity: 'base'
					}) || compareTitles(left, right)
			);
			break;
		case 'album':
			sorted.sort(
				(left, right) =>
					(left.album ?? '~').localeCompare(right.album ?? '~', undefined, {
						sensitivity: 'base'
					}) || compareTitles(left, right)
			);
			break;
		case 'duration':
			sorted.sort(
				(left, right) =>
					(right.duration_secs ?? -1) - (left.duration_secs ?? -1) || compareTitles(left, right)
			);
			break;
		case 'bpm':
			sorted.sort(
				(left, right) =>
					(left.bpm ?? Number.POSITIVE_INFINITY) - (right.bpm ?? Number.POSITIVE_INFINITY) ||
					compareTitles(left, right)
			);
			break;
		case 'year':
			sorted.sort(
				(left, right) => (right.year ?? -1) - (left.year ?? -1) || compareTitles(left, right)
			);
			break;
		case 'likes':
			sorted.sort(
				(left, right) =>
					trackLikeCount(right) - trackLikeCount(left) ||
					Number(trackLiked(right)) - Number(trackLiked(left)) ||
					compareTitles(left, right)
			);
			break;
		case 'recent':
			sorted.sort(
				(left, right) =>
					(right.added_at_secs ?? 0) - (left.added_at_secs ?? 0) || compareTitles(left, right)
			);
			break;
		default:
			sorted.sort(compareTitles);
	}
	return sorted;
}

// ---------------------------------------------------------------------------
// Liked toggle / host identity command result normalization
// ---------------------------------------------------------------------------

export interface ToggleLikeOutcome {
	snapshot?: PartySnapshot;
	liked?: boolean;
	likeCount?: number;
}

function looksLikeSnapshot(value: Record<string, unknown>): boolean {
	return (
		Array.isArray(value.members) ||
		Array.isArray(value.pending_proposals) ||
		'current_playback' in value ||
		'party_name' in value
	);
}

export function extractToggleLikeOutcome(raw: unknown): ToggleLikeOutcome {
	if (typeof raw === 'boolean') return { liked: raw };
	const record = objectRecord(raw);
	if (!record) return {};
	const outcome: ToggleLikeOutcome = {};
	const nestedSnapshot = objectRecord(record.snapshot);
	if (nestedSnapshot && looksLikeSnapshot(nestedSnapshot)) {
		outcome.snapshot = nestedSnapshot as unknown as PartySnapshot;
	} else if (looksLikeSnapshot(record)) {
		outcome.snapshot = record as unknown as PartySnapshot;
	}
	const trackRecord = objectRecord(record.track) ?? record;
	if (typeof trackRecord.host_liked === 'boolean') outcome.liked = trackRecord.host_liked;
	else if (typeof trackRecord.liked === 'boolean') outcome.liked = trackRecord.liked;
	else if (typeof trackRecord.liked_now === 'boolean') outcome.liked = trackRecord.liked_now;
	else if (typeof record.liked === 'boolean') outcome.liked = record.liked;
	const likeCount = firstNumber(
		trackRecord.like_count,
		record.like_count,
		trackRecord.likeCount,
		record.likeCount
	);
	if (likeCount != null) outcome.likeCount = Math.max(0, Math.floor(likeCount));
	return outcome;
}

export interface HostIdentityResult {
	settings?: AppSettings;
	snapshot?: PartySnapshot;
}

export function extractHostIdentityResult(raw: unknown): HostIdentityResult {
	const record = objectRecord(raw);
	if (!record) return {};
	const result: HostIdentityResult = {};
	const settingsRecord =
		objectRecord(record.settings) ??
		('auto_dj_profile' in record || 'reccobeats_enabled' in record || 'host_name' in record
			? record
			: null);
	if (settingsRecord) result.settings = settingsRecord as unknown as AppSettings;
	const snapshotRecord =
		objectRecord(record.snapshot) ?? (looksLikeSnapshot(record) ? record : null);
	if (snapshotRecord) result.snapshot = snapshotRecord as unknown as PartySnapshot;
	return result;
}

// ---------------------------------------------------------------------------
// Host identity validation and display
// ---------------------------------------------------------------------------

export type HostFieldErrorReason = 'empty' | 'too_long' | 'control';

export type HostFieldValidation =
	{ ok: true; value: string } | { ok: false; reason: HostFieldErrorReason };

const CONTROL_CHARS = /[\u0000-\u001f\u007f]/;

export function validateHostNameInput(raw: string): HostFieldValidation {
	const text = typeof raw === 'string' ? raw : '';
	if (CONTROL_CHARS.test(text)) return { ok: false, reason: 'control' };
	const value = text.trim();
	if (!value) return { ok: false, reason: 'empty' };
	if (Array.from(value).length > HOST_NAME_MAX_CHARS) return { ok: false, reason: 'too_long' };
	return { ok: true, value };
}

/** The host badge label is permanently `Host`; only the Master display name is editable. */
export function resolveHostLabel(
	_snapshot?: PartySnapshot | null,
	_settings?: AppSettings | null
): string {
	return 'Host';
}

export function resolveHostDisplayName(
	snapshot: PartySnapshot | null | undefined,
	settings: AppSettings | null | undefined
): string {
	const host = snapshot?.members?.find((member) => member.is_host || member.participant === 'host');
	const fromMember = host?.display_name?.trim();
	if (fromMember) return fromMember;
	const fromSettings = typeof settings?.host_name === 'string' ? settings.host_name.trim() : '';
	return fromSettings || 'Host';
}

// ---------------------------------------------------------------------------
// Search suggestion keyboard preview
// ---------------------------------------------------------------------------

export interface SearchSuggestionPreviewInput {
	key: 'ArrowDown' | 'ArrowUp';
	open: boolean;
	activeIndex: number;
	currentValue: string;
	baseValue: string | null;
	optionTexts: readonly string[];
}

export interface SearchSuggestionPreviewResult {
	handled: boolean;
	activeIndex: number;
	value: string;
	baseValue: string | null;
}

/**
 * Computes the next highlighted suggestion and input preview value for
 * ArrowDown/ArrowUp navigation without wrapping. The first preview captures the
 * typed base term; ArrowUp from index 0 restores it and clears the highlight.
 */
export function searchSuggestionPreview(
	input: SearchSuggestionPreviewInput
): SearchSuggestionPreviewResult {
	const unchanged: SearchSuggestionPreviewResult = {
		handled: false,
		activeIndex: input.activeIndex,
		value: input.currentValue,
		baseValue: input.baseValue
	};
	const count = input.optionTexts.length;
	if (count === 0) return unchanged;
	if (input.key === 'ArrowDown') {
		const nextIndex =
			!input.open || input.activeIndex < 0 ? 0 : Math.min(input.activeIndex + 1, count - 1);
		const nextText = input.optionTexts[nextIndex];
		return {
			handled: true,
			activeIndex: nextIndex,
			value: typeof nextText === 'string' ? nextText : input.currentValue,
			baseValue: input.baseValue ?? input.currentValue
		};
	}
	if (!input.open) return unchanged;
	if (input.activeIndex <= 0) {
		if (input.activeIndex < 0 && input.baseValue === null) return unchanged;
		return {
			handled: true,
			activeIndex: -1,
			value: input.baseValue ?? input.currentValue,
			baseValue: null
		};
	}
	const nextIndex = Math.min(input.activeIndex - 1, count - 1);
	const nextText = input.optionTexts[nextIndex];
	return {
		handled: true,
		activeIndex: nextIndex,
		value: typeof nextText === 'string' ? nextText : input.currentValue,
		baseValue: input.baseValue ?? input.currentValue
	};
}

// ---------------------------------------------------------------------------
// Artist suggestion merging
// ---------------------------------------------------------------------------

function normalizeSuggestionProvider(value: unknown): string {
	return typeof value === 'string' ? value.trim().toLowerCase() : '';
}

/** Unique lowercased provider identifiers from primary `provider` plus additive `providers`. */
export function artistSuggestionProviders(suggestion: {
	provider?: string | null;
	providers?: readonly string[] | null;
}): string[] {
	const result: string[] = [];
	const seen = new Set<string>();
	const add = (value: unknown) => {
		const clean = normalizeSuggestionProvider(value);
		if (!clean || seen.has(clean)) return;
		seen.add(clean);
		result.push(clean);
	};
	add(suggestion.provider);
	if (Array.isArray(suggestion.providers)) {
		for (const provider of suggestion.providers) add(provider);
	}
	return result;
}

function suggestionIconUrl(value: unknown): string | null {
	if (typeof value !== 'string') return null;
	const clean = value.trim();
	return clean || null;
}

/**
 * Defensive client-side merge of artist suggestions from multiple providers.
 * Artists are grouped by trimmed, case-insensitive name; provider lists are
 * unioned in order, availability flags are ORed, and the first non-empty icon
 * is preserved. Non-artist suggestions pass through unchanged.
 */
export function mergeArtistSuggestions(
	suggestions: readonly SearchSuggestion[]
): SearchSuggestion[] {
	const merged: SearchSuggestion[] = [];
	const artistIndex = new Map<string, number>();
	for (const suggestion of suggestions) {
		if (suggestion.kind !== 'artist') {
			merged.push(suggestion);
			continue;
		}
		const artist =
			(suggestion.artist ?? suggestion.text ?? '')
				.replace(/[\u0000-\u001f\u007f]/g, ' ')
				.replace(/\s+/g, ' ')
				.trim() || suggestion.text.trim();
		const key = artist.toLowerCase();
		const providers = artistSuggestionProviders(suggestion);
		const primary = normalizeSuggestionProvider(suggestion.provider) || providers[0] || '';
		const existingIndex = key ? artistIndex.get(key) : undefined;
		if (existingIndex === undefined) {
			if (key) artistIndex.set(key, merged.length);
			const next: SearchSuggestion = {
				...suggestion,
				provider: primary || suggestion.provider,
				providers,
				icon_url: suggestionIconUrl(suggestion.icon_url),
				cached: Boolean(suggestion.cached),
				local: Boolean(suggestion.local)
			};
			merged.push(next);
			continue;
		}
		const existing = merged[existingIndex];
		if (!existing) continue;
		const mergedProviders = artistSuggestionProviders(existing);
		for (const provider of providers) {
			if (!mergedProviders.includes(provider)) mergedProviders.push(provider);
		}
		const nextPrimary = normalizeSuggestionProvider(existing.provider) || mergedProviders[0];
		const next: SearchSuggestion = {
			...existing,
			provider: nextPrimary || existing.provider || suggestion.provider,
			providers: mergedProviders,
			icon_url: suggestionIconUrl(existing.icon_url) ?? suggestionIconUrl(suggestion.icon_url),
			cached: existing.cached || Boolean(suggestion.cached),
			local: existing.local || Boolean(suggestion.local)
		};
		merged[existingIndex] = next;
	}
	return merged;
}

// ---------------------------------------------------------------------------
// Auto-fill helpers
// ---------------------------------------------------------------------------

export function autoFillPendingProposal(
	snapshot: PartySnapshot | null | undefined
): PendingProposalView | null {
	return (
		(snapshot?.pending_proposals ?? []).find((proposal) => Boolean(proposal.auto_filled)) ?? null
	);
}

// ---------------------------------------------------------------------------
// Power / analysis status
// ---------------------------------------------------------------------------

export interface NormalizedPowerState {
	available: boolean;
	onBattery: boolean | null;
	charging: boolean | null;
	lowBattery: boolean | null;
	powerSaver: boolean | null;
	batteryPercent: number | null;
	backgroundPaused: boolean | null;
	reason: string | null;
}

export type AnalysisPowerStatusCode =
	| 'unavailable'
	| 'paused'
	| 'power_saver'
	| 'low_battery'
	| 'on_battery'
	| 'charging'
	| 'plugged_in';

export function normalizePowerState(raw: unknown): NormalizedPowerState | null {
	const envelope = objectRecord(raw);
	if (!envelope) return null;
	const record =
		objectRecord(envelope.power_state) ??
		objectRecord(envelope.powerState) ??
		objectRecord(envelope.state) ??
		objectRecord(envelope.power) ??
		envelope;
	const onBattery = firstBoolean(
		record.on_battery,
		record.onBattery,
		record.battery,
		record.using_battery
	);
	const charging = firstBoolean(record.charging, record.is_charging, record.ac_connected);
	const lowBattery = firstBoolean(record.low_battery, record.lowBattery, record.battery_low);
	const powerSaver = firstBoolean(
		record.power_saver,
		record.powerSaver,
		record.power_save_mode,
		record.saver
	);
	const batteryPercent = firstNumber(
		record.battery_percent,
		record.batteryPercent,
		record.battery_level,
		record.batteryLevel,
		record.percent,
		record.level
	);
	const backgroundPaused = firstBoolean(
		record.background_paused,
		record.background_analysis_paused,
		record.analysis_paused,
		record.backgroundPaused,
		record.paused
	);
	const reason = firstString(
		record.reason,
		record.pause_reason,
		record.pauseReason,
		record.message,
		record.status
	);
	const explicitAvailable = firstBoolean(record.available);
	const hasKnownField =
		explicitAvailable != null ||
		onBattery != null ||
		charging != null ||
		lowBattery != null ||
		powerSaver != null ||
		batteryPercent != null ||
		backgroundPaused != null ||
		reason != null;
	if (!hasKnownField) return null;
	return {
		available: explicitAvailable ?? true,
		onBattery,
		charging,
		lowBattery,
		powerSaver,
		batteryPercent:
			batteryPercent != null && Number.isFinite(batteryPercent)
				? Math.min(100, Math.max(0, Math.round(batteryPercent)))
				: null,
		backgroundPaused,
		reason
	};
}

export function analysisPowerStatusCode(
	state: NormalizedPowerState | null | undefined,
	pauseOnBattery: boolean
): AnalysisPowerStatusCode {
	if (!state?.available) return 'unavailable';
	if (state.backgroundPaused === true) return 'paused';
	if (!pauseOnBattery) return 'plugged_in';
	if (state.powerSaver) return 'power_saver';
	if (state.lowBattery) return 'low_battery';
	if (state.onBattery && state.charging !== true) return 'on_battery';
	if (state.onBattery && state.charging) return 'charging';
	return 'plugged_in';
}

// ---------------------------------------------------------------------------
// Collection background activity (spec 028)
// ---------------------------------------------------------------------------

export type CollectionFolderScanState = 'idle' | 'queued' | 'scanning';
export type CollectionActivityPhase = 'idle' | 'scanning' | 'metadata' | 'analyzing';
export type CollectionActivityPauseSource = 'power' | 'playback' | null;
export type CollectionFolderStorageLabel = 'internal' | 'sd' | null;

export interface CollectionActivityState {
	idle: boolean;
	phase: CollectionActivityPhase;
	activePhase: Exclude<CollectionActivityPhase, 'idle'> | null;
	scanningFolders: string[];
	queuedFolders: string[];
	scanningFolderCount: number;
	queuedFolderCount: number;
	/** Aggregate scan percentage `0..100`, or `null` when the scan is indeterminate. */
	scanProgress: number | null;
	metadataPendingCount: number;
	metadataProbedCount: number;
	metadataTotalCount: number;
	unanalyzedCount: number;
	analyzedCount: number;
	folderTrackCount: number;
	pendingCount: number;
	analyzingCount: number;
	/** Legacy library-wide analysis percentage `0..100` (not used for on-demand progress UI). */
	analysisPercent: number;
	/** Active foreground analysis stage progress `0..100`, or `null` when unknown/idle. */
	analysisProgress: number | null;
	paused: boolean;
	pauseReason: string | null;
	pauseSource: CollectionActivityPauseSource;
}

function nonNegativeCount(value: unknown): number | null {
	if (typeof value !== 'number' || !Number.isFinite(value) || value < 0) return null;
	return Math.floor(value);
}

export function collectionFolderScanState(
	folder: Pick<CollectionFolder, 'scan_state'> | null | undefined
): CollectionFolderScanState {
	const raw = typeof folder?.scan_state === 'string' ? folder.scan_state.trim().toLowerCase() : '';
	if (raw === 'queued') return 'queued';
	if (raw === 'scanning') return 'scanning';
	return 'idle';
}

export function collectionFolderScanPercent(
	folder: Pick<CollectionFolder, 'scan_progress'> | null | undefined
): number | null {
	const raw = folder?.scan_progress;
	if (typeof raw !== 'number' || !Number.isFinite(raw)) return null;
	return Math.round(Math.min(1, Math.max(0, raw)) * 100);
}

/**
 * Derives the removable storage medium from a SAF tree URI in `folder.path`.
 * Android exposes internal storage as the `primary` volume and SD cards as a
 * volume id such as `1A2B-3C4D`. Native and unknown volumes return `null`.
 */
export function collectionFolderStorageLabel(
	folder: Pick<CollectionFolder, 'path'> | null | undefined
): CollectionFolderStorageLabel {
	const path = typeof folder?.path === 'string' ? folder.path.trim() : '';
	if (!path) return null;
	const marker = /(?:^|\/)tree\//i.exec(path);
	if (!marker) return null;
	const rawTree = path.slice(marker.index + marker[0].length).split(/[/?#]/)[0] ?? '';
	if (!rawTree) return null;
	let tree = rawTree;
	try {
		tree = decodeURIComponent(rawTree);
	} catch {
		tree = rawTree.replace(/%3a/gi, ':');
	}
	const lowerTree = tree.toLowerCase();
	if (lowerTree.includes('primary') || rawTree.toLowerCase().includes('primary')) {
		return 'internal';
	}
	const volume = lowerTree.split(/[:/]/)[0] ?? '';
	if (/^[a-z0-9]{4}-[a-z0-9]{4}$/.test(volume)) return 'sd';
	return null;
}

/**
 * Derives the global background collection activity shown below the Master
 * header. Scan progress takes priority, then lightweight tag probing, then
 * on-demand track analysis. Tracks that are only `unanalyzed` stay idle.
 */
/**
 * True only while playback is actively running or transiently preparing/loading.
 * `PlaybackStatus.playing` stays true for a loaded paused track, so pausing must not
 * count as active playback for background activity or analysis gating.
 */
export function isCollectionPlaybackActive(
	playback: { playing?: boolean; paused?: boolean; preparing?: boolean } | null | undefined,
	extras: { audioBusy?: boolean; awaitingAudio?: boolean } = {}
): boolean {
	return Boolean(
		(playback?.playing === true && playback?.paused !== true) ||
		playback?.preparing === true ||
		extras.audioBusy === true ||
		extras.awaitingAudio === true
	);
}

export function collectionActivityState(
	collection: CollectionSnapshot | null | undefined,
	powerStatus?: NormalizedPowerState | null,
	playbackActive = false
): CollectionActivityState {
	const folders = Array.isArray(collection?.folders) ? collection.folders : [];
	const tracks = Array.isArray(collection?.tracks) ? collection.tracks : [];
	const scanning: CollectionFolder[] = [];
	const queued: CollectionFolder[] = [];
	const knownScanPercents: number[] = [];
	for (const folder of folders) {
		const state = collectionFolderScanState(folder);
		if (state === 'scanning') {
			scanning.push(folder);
			const percent = collectionFolderScanPercent(folder);
			if (percent != null) knownScanPercents.push(percent);
		} else if (state === 'queued') {
			queued.push(folder);
		}
	}
	const folderLabel = (folder: CollectionFolder) =>
		folder.name?.trim() || folder.path?.trim() || folder.id;
	const scanningFolders = scanning.map(folderLabel);
	const queuedFolders = queued.map(folderLabel);

	const folderTrackSum = folders.reduce(
		(sum, folder) => sum + (nonNegativeCount(folder.track_count) ?? 0),
		0
	);
	const folderAnalyzedSum = folders.reduce(
		(sum, folder) => sum + (nonNegativeCount(folder.analyzed_count) ?? 0),
		0
	);
	const folderPendingSum = folders.reduce(
		(sum, folder) => sum + (nonNegativeCount(folder.pending_count) ?? 0),
		0
	);
	const folderMetadataPending = folders.map((folder) =>
		nonNegativeCount(folder.metadata_pending_count)
	);
	const folderMetadataProbed = folders.map((folder) =>
		nonNegativeCount(folder.metadata_probed_count)
	);
	const folderUnanalyzed = folders.map((folder) => nonNegativeCount(folder.unanalyzed_count));
	const folderTrackCount =
		nonNegativeCount(collection?.folder_track_count) ??
		(folders.length > 0
			? folderTrackSum
			: tracks.filter((track) => track.origin === 'folder').length);
	const analyzedCount =
		folders.length > 0
			? folderAnalyzedSum
			: (nonNegativeCount(collection?.analyzed_track_count) ??
				tracks.filter((track) => track.origin === 'folder' && track.analysis_state === 'done')
					.length);
	const metadataPendingCount =
		nonNegativeCount(collection?.metadata_pending_count) ??
		(folderMetadataPending.some((value) => value != null)
			? folderMetadataPending.reduce<number>((sum, value) => sum + (value ?? 0), 0)
			: tracks.filter((track) => track.metadata_probed === false).length);
	const metadataProbedCount =
		nonNegativeCount(collection?.metadata_probed_count) ??
		(folderMetadataProbed.some((value) => value != null)
			? folderMetadataProbed.reduce<number>((sum, value) => sum + (value ?? 0), 0)
			: tracks.filter((track) => track.metadata_probed === true).length);
	const metadataTotalCount = folderTrackCount;
	const unanalyzedCount =
		nonNegativeCount(collection?.unanalyzed_count) ??
		(folderUnanalyzed.some((value) => value != null)
			? folderUnanalyzed.reduce<number>((sum, value) => sum + (value ?? 0), 0)
			: tracks.filter((track) => track.analysis_state === 'unanalyzed').length);
	const pendingCount =
		nonNegativeCount(collection?.pending_count) ??
		(folders.length > 0
			? folderPendingSum
			: tracks.filter((track) => track.analysis_state === 'pending').length);
	const analyzingCount =
		nonNegativeCount(collection?.analyzing_count) ??
		tracks.filter((track) => track.analysis_state === 'analyzing').length;
	const analysisPercent =
		folderTrackCount > 0
			? Math.min(100, Math.max(0, Math.round((analyzedCount / folderTrackCount) * 100)))
			: 0;
	const analyzingProgressValues =
		analyzingCount > 0
			? tracks
					.filter(
						(track) =>
							track.provider === 'local' &&
							track.origin === 'folder' &&
							track.analysis_state === 'analyzing' &&
							typeof track.analysis_progress === 'number' &&
							Number.isFinite(track.analysis_progress)
					)
					.map((track) => Math.min(1, Math.max(0, track.analysis_progress ?? 0)))
			: [];
	const analysisProgress =
		analyzingProgressValues.length > 0
			? Math.round(Math.max(...analyzingProgressValues) * 100)
			: null;
	const scanProgress =
		knownScanPercents.length > 0
			? Math.round(
					knownScanPercents.reduce((sum, value) => sum + value, 0) / knownScanPercents.length
				)
			: null;
	const scanActive = scanningFolders.length > 0 || queuedFolders.length > 0;
	const active = scanActive || metadataPendingCount > 0 || pendingCount + analyzingCount > 0;
	const activePhase: Exclude<CollectionActivityPhase, 'idle'> | null = !active
		? null
		: scanActive
			? 'scanning'
			: metadataPendingCount > 0
				? 'metadata'
				: 'analyzing';
	const phase: CollectionActivityPhase = activePhase ?? 'idle';
	const powerReason = typeof powerStatus?.reason === 'string' ? powerStatus.reason.trim() : '';
	const pausedByPower =
		powerStatus?.backgroundPaused === true ||
		(powerStatus?.backgroundPaused == null && powerReason.length > 0);
	const pausedByPlayback = !pausedByPower && playbackActive === true;
	const paused =
		(phase === 'metadata' && pausedByPower) ||
		(phase === 'analyzing' && analysisProgress == null && (pausedByPower || pausedByPlayback));
	const pauseSource: CollectionActivityPauseSource = paused
		? pausedByPower
			? 'power'
			: 'playback'
		: null;
	return {
		idle: !active,
		phase,
		activePhase,
		scanningFolders,
		queuedFolders,
		scanningFolderCount: scanningFolders.length,
		queuedFolderCount: queuedFolders.length,
		scanProgress,
		metadataPendingCount,
		metadataProbedCount,
		metadataTotalCount,
		unanalyzedCount,
		analyzedCount,
		folderTrackCount,
		pendingCount,
		analyzingCount,
		analysisPercent,
		analysisProgress,
		paused,
		pauseReason: paused && pausedByPower ? powerReason || null : null,
		pauseSource
	};
}

// ---------------------------------------------------------------------------
// Storage stats and cache maintenance
// ---------------------------------------------------------------------------

export interface NormalizedStorageCategory {
	key: string;
	label: string;
	bytes: number;
	detail: string | null;
}

export interface NormalizedStorageStats {
	totalBytes: number;
	freeBytes: number | null;
	categories: NormalizedStorageCategory[];
}

const STORAGE_CATEGORY_LABELS: Record<string, string> = {
	database: 'Database',
	db: 'Database',
	wal: 'Database WAL',
	audio: 'Audio cache',
	audio_cache: 'Audio cache',
	thumbnails: 'Thumbnails',
	thumbnail: 'Thumbnails',
	lyrics: 'Lyrics',
	models: 'Models',
	analyses: 'Analyses',
	analysis: 'Analyses',
	waveforms: 'Waveforms',
	waveform: 'Waveforms',
	inference_cache: 'Inference cache',
	inference: 'Inference cache',
	legacy_sidecars: 'Legacy sidecars',
	legacy: 'Legacy sidecars',
	other: 'Other'
};

function canonicalStorageKey(key: string): string {
	return key
		.trim()
		.toLowerCase()
		.replace(/-/g, '_')
		.replace(/_bytes$/, '');
}

export function storageCategoryLabel(key: string): string {
	const canonical = canonicalStorageKey(key);
	const known = STORAGE_CATEGORY_LABELS[canonical];
	if (known) return known;
	return canonical
		.replaceAll('_', ' ')
		.replace(/\b\w/g, (letter) => letter.toUpperCase())
		.trim();
}

function storageBytesFromRecord(record: Record<string, unknown>): number | null {
	const bytes = firstNumber(
		record.bytes,
		record.size_bytes,
		record.sizeBytes,
		record.size,
		record.used_bytes,
		record.value,
		record.total_bytes
	);
	return bytes != null && bytes >= 0 ? bytes : null;
}

function storageDetailFromRecord(record: Record<string, unknown>): string | null {
	const detail = firstString(record.detail, record.description, record.label, record.name);
	const files = firstNumber(record.files, record.file_count, record.count, record.rows);
	if (files != null && files >= 0) {
		const filesLabel = `${Math.floor(files)} ${Math.floor(files) === 1 ? 'file' : 'files'}`;
		return detail && detail !== filesLabel ? `${detail} · ${filesLabel}` : filesLabel;
	}
	return detail;
}

export function normalizeStorageStats(
	raw: unknown,
	...legacyArgs: unknown[]
): NormalizedStorageStats {
	const source = raw ?? (legacyArgs.length > 0 ? legacyArgs[0] : null);
	const record = objectRecord(source);
	const categories: NormalizedStorageCategory[] = [];
	const seenCanonical = new Set<string>();
	const pushCategory = (
		key: string,
		bytes: number,
		detail: string | null = null,
		labelOverride?: string | null
	) => {
		if (!Number.isFinite(bytes) || bytes < 0) return;
		const canonical = canonicalStorageKey(key) || 'other';
		if (seenCanonical.has(canonical)) return;
		seenCanonical.add(canonical);
		const label = labelOverride?.trim() || storageCategoryLabel(canonical);
		categories.push({
			key: canonical,
			label,
			bytes: Math.round(bytes),
			detail: detail?.trim() || null
		});
	};

	if (Array.isArray(source)) {
		source.forEach((entry, index) => {
			const numeric = finiteNumber(entry);
			if (numeric != null) {
				pushCategory(`category_${index + 1}`, numeric);
				return;
			}
			const item = objectRecord(entry);
			if (!item) return;
			const key =
				firstString(item.key, item.scope, item.id, item.name, item.label) ??
				`category_${index + 1}`;
			const bytes = storageBytesFromRecord(item);
			if (bytes == null) return;
			pushCategory(key, bytes, storageDetailFromRecord(item), firstString(item.label, item.name));
		});
	} else if (record) {
		const categoryCollection =
			(Array.isArray(record.categories) && record.categories) ||
			(Array.isArray(record.breakdown) && record.breakdown) ||
			(Array.isArray(record.entries) && record.entries) ||
			(Array.isArray(record.items) && record.items) ||
			null;
		if (categoryCollection) {
			categoryCollection.forEach((entry, index) => {
				const item = objectRecord(entry);
				if (!item) {
					const numeric = finiteNumber(entry);
					if (numeric != null) pushCategory(`category_${index + 1}`, numeric);
					return;
				}
				const key =
					firstString(item.key, item.scope, item.id, item.name, item.label) ??
					`category_${index + 1}`;
				const bytes = storageBytesFromRecord(item);
				if (bytes == null) return;
				pushCategory(key, bytes, storageDetailFromRecord(item), firstString(item.label, item.name));
			});
		} else {
			const categoryMap =
				objectRecord(record.categories) ??
				objectRecord(record.breakdown) ??
				objectRecord(record.entries) ??
				objectRecord(record.items) ??
				record;
			for (const [key, value] of Object.entries(categoryMap)) {
				const canonical = canonicalStorageKey(key);
				if (
					[
						'total',
						'total_size',
						'free',
						'free_space',
						'free_bytes',
						'available',
						'available_bytes',
						'disk_free',
						'disk_free_bytes',
						'fs_free_bytes'
					].includes(canonical)
				) {
					continue;
				}
				const nested = objectRecord(value);
				const bytes = nested ? storageBytesFromRecord(nested) : finiteNumber(value);
				if (bytes == null) continue;
				pushCategory(
					key,
					bytes,
					nested ? storageDetailFromRecord(nested) : null,
					nested ? firstString(nested.label, nested.name) : null
				);
			}
		}
	}

	let totalBytes = record
		? firstNumber(record.total_bytes, record.totalBytes, record.total, record.total_size_bytes)
		: null;
	if (totalBytes == null || totalBytes < 0) {
		totalBytes = categories.reduce((sum, category) => sum + category.bytes, 0);
	}
	let freeBytes = record
		? firstNumber(
				record.free_bytes,
				record.freeBytes,
				record.free_space_bytes,
				record.free_space,
				record.available_bytes,
				record.disk_free_bytes,
				record.fs_free_bytes
			)
		: null;
	if (freeBytes != null && freeBytes < 0) freeBytes = null;
	return {
		totalBytes: Math.round(totalBytes),
		freeBytes: freeBytes != null ? Math.round(freeBytes) : null,
		categories: categories.sort((left, right) => right.bytes - left.bytes)
	};
}

export const CACHE_CLEAR_SCOPES: readonly CacheClearScope[] = [
	'audio',
	'thumbnails',
	'lyrics',
	'models',
	'analyses',
	'waveforms',
	'inference_cache',
	'all_derived'
];

export function cacheClearConfirmMessage(scope: CacheClearScope): string {
	switch (scope) {
		case 'audio':
			return 'Removes downloaded audio cache files. Cached tracks will need the internet to play again. Your local music folders are never touched.';
		case 'thumbnails':
			return 'Clears cached artwork thumbnails. They will be downloaded again when needed.';
		case 'lyrics':
			return 'Clears cached lyrics. They will be fetched again when needed.';
		case 'models':
			return 'Removes locally stored analysis models. They will be downloaded and validated again before analysis resumes.';
		case 'analyses':
			return 'Clears stored analyses and style tags. Affected tracks return to the analysis queue and can be analyzed again.';
		case 'waveforms':
			return 'Clears stored waveform peaks. Waveforms are recomputed when tracks are analyzed or played.';
		case 'inference_cache':
			return 'Clears cached model inference results. Future analyses will run inference again.';
		default:
			return 'Clears every derived cache (audio files, thumbnails, lyrics, models, analyses, waveforms and inference cache). Local music files and library metadata are never deleted.';
	}
}

export function cacheClearScopeLabel(scope: CacheClearScope | string): string {
	switch (scope) {
		case 'audio':
			return 'Audio cache';
		case 'thumbnails':
			return 'Thumbnails';
		case 'lyrics':
			return 'Lyrics';
		case 'models':
			return 'Models';
		case 'analyses':
			return 'Analyses';
		case 'waveforms':
			return 'Waveforms';
		case 'inference_cache':
			return 'Inference cache';
		case 'all_derived':
			return 'All derived caches';
		default:
			return storageCategoryLabel(scope);
	}
}

// ---------------------------------------------------------------------------
// Export/import result normalization
// ---------------------------------------------------------------------------

export interface NormalizedTransferResult {
	cancelled: boolean;
	ok: boolean;
	path: string | null;
	message: string | null;
}

export function normalizeTransferResult(
	raw: unknown,
	action: 'export' | 'import'
): NormalizedTransferResult {
	if (raw == null || raw === false) {
		return { cancelled: true, ok: false, path: null, message: null };
	}
	if (raw === true) {
		return { cancelled: false, ok: true, path: null, message: null };
	}
	if (typeof raw === 'string') {
		const text = raw.trim();
		if (!text) return { cancelled: true, ok: false, path: null, message: null };
		return { cancelled: false, ok: true, path: text, message: null };
	}
	const record = objectRecord(raw);
	if (!record) return { cancelled: false, ok: true, path: null, message: null };
	const cancelled =
		record.cancelled === true ||
		record.canceled === true ||
		(record.ok === false && /cancel/i.test(String(record.message ?? record.error ?? '')));
	const okValue =
		booleanValue(record.ok) ?? booleanValue(record.success) ?? booleanValue(record.completed);
	const errorMessage = firstString(record.error, record.error_message);
	const message = firstString(record.message, record.detail, record.summary);
	const path = firstString(
		record.path,
		record.file_path,
		record.filePath,
		record.saved_path,
		record.opened_path,
		record.file
	);
	if (cancelled) return { cancelled: true, ok: false, path: null, message };
	if (errorMessage) return { cancelled: false, ok: false, path: null, message: errorMessage };
	if (action === 'import' && !message) {
		const mode = firstString(record.mode);
		const folderCount = firstNumber(record.folders);
		const trackCount = firstNumber(record.tracks);
		const likeCount = firstNumber(record.likes);
		const historyCount = firstNumber(record.history);
		const parts: string[] = [];
		if (mode) parts.push(mode.toLowerCase() === 'replace' ? 'Replaced' : 'Merged');
		if (folderCount != null) {
			parts.push(`${Math.floor(folderCount)} folder${Math.floor(folderCount) === 1 ? '' : 's'}`);
		}
		if (trackCount != null) {
			parts.push(`${Math.floor(trackCount)} track${Math.floor(trackCount) === 1 ? '' : 's'}`);
		}
		if (likeCount != null) {
			parts.push(`${Math.floor(likeCount)} like${Math.floor(likeCount) === 1 ? '' : 's'}`);
		}
		if (historyCount != null) {
			parts.push(
				`${Math.floor(historyCount)} history ${Math.floor(historyCount) === 1 ? 'entry' : 'entries'}`
			);
		}
		if (parts.length > 0) {
			return { cancelled: false, ok: true, path, message: parts.join(' · ') };
		}
	}
	const ok = okValue != null ? okValue : true;
	return { cancelled: false, ok, path, message };
}

// ---------------------------------------------------------------------------
// Settings normalization helpers
// ---------------------------------------------------------------------------

export function normalizeNotificationPreferences(
	raw: Partial<NotificationPreferences> | null | undefined
): NotificationPreferences {
	return {
		master_muted: raw?.master_muted === true,
		guest_presence: raw?.guest_presence !== false,
		skip_votes: raw?.skip_votes !== false,
		likes: raw?.likes !== false,
		queue: raw?.queue !== false
	};
}

/** Builds a structured quality badge descriptor for a local/cached track. */
export function localTrackQuality(track: CollectionTrack): QualityInfo | null {
	if (track.quality) return track.quality;
	const rawFormat = (track.format ?? track.container_format ?? track.codec ?? '')
		.trim()
		.toLowerCase();
	const fileName = (track.file_name ?? '').trim().toLowerCase();
	const extension =
		rawFormat || (fileName.includes('.') ? fileName.substring(fileName.lastIndexOf('.') + 1) : '');
	if (!extension) return null;
	const containerMap: Record<string, { codec: string; container: string; lossless?: boolean }> = {
		flac: { codec: 'flac', container: 'flac', lossless: true },
		wav: { codec: 'pcm', container: 'wav', lossless: true },
		wave: { codec: 'pcm', container: 'wav', lossless: true },
		aiff: { codec: 'pcm', container: 'aiff', lossless: true },
		aif: { codec: 'pcm', container: 'aiff', lossless: true },
		alac: { codec: 'alac', container: 'm4a', lossless: true },
		m4a: { codec: 'aac', container: 'm4a' },
		mp4: { codec: 'aac', container: 'mp4' },
		aac: { codec: 'aac', container: 'aac' },
		mp3: { codec: 'mp3', container: 'mp3' },
		ogg: { codec: 'vorbis', container: 'ogg' },
		oga: { codec: 'vorbis', container: 'ogg' },
		opus: { codec: 'opus', container: 'opus' },
		webm: { codec: 'opus', container: 'webm' },
		mkv: { codec: 'opus', container: 'mkv' },
		caf: { codec: 'aac', container: 'caf' }
	};
	const mapped = containerMap[extension] ?? { codec: extension, container: extension };
	const bitrate =
		typeof track.bitrate_kbps === 'number' && track.bitrate_kbps > 0 ? track.bitrate_kbps : null;
	const tier: QualityInfo['tier'] = mapped.lossless
		? 'lossless'
		: bitrate == null
			? 'unknown'
			: bitrate >= 160
				? 'high'
				: bitrate >= 96
					? 'medium'
					: 'low';
	return {
		tier,
		codec: mapped.codec,
		container: mapped.container,
		bitrate_kbps: bitrate,
		sample_rate_hz: track.sample_rate_hz ?? null,
		bit_depth: track.bit_depth ?? null,
		channels: track.channels ?? null
	};
}
