import { describe, expect, it } from 'vitest';
import {
	cleanArtist,
	cleanText,
	groupSearchResultRows,
	isCursorExpiredError,
	mergeSearchResultPages,
	normalizeArtistFilter,
	normalizeSuggestions,
	resultBadgeState,
	resultIdentity,
	resultKey,
	resultSources,
	structuredErrorCode,
	trackKey
} from './discovery';
import { formatByteSize, localTrackQuality, resolveHostLabel, trackLikeCount } from './library';
import type { MusicSearchResult } from './api';

function makeResult(overrides: Partial<MusicSearchResult> = {}): MusicSearchResult {
	return {
		provider: 'youtube',
		source_id: 'v1',
		title: 'Song',
		artist: 'Artist',
		duration_secs: 200,
		thumbnail_url: null,
		cached: false,
		local: false,
		merge_key: 'youtube:v1',
		sources: [],
		...overrides
	};
}

describe('shared search/format helper migrations', () => {
	it('cleans text and artist fields through shared helpers', () => {
		expect(cleanText('  Hello\u0000 world\n')).toBe('Hello world');
		expect(cleanArtist('   ')).toBeNull();
		expect(cleanArtist('Artist')).toBe('Artist');
		expect(normalizeArtistFilter('a'.repeat(250))?.length).toBe(200);
		expect(cleanArtist('a'.repeat(250))?.length).toBe(200);
	});

	it('keeps stable track/result identities and merges pages without duplicates', () => {
		expect(trackKey('youtube', 'v1')).toBe('youtube:v1');
		expect(trackKey(null, null)).toBe(':');
		const first = makeResult({ merge_key: 'youtube:v1' });
		expect(resultKey(first)).toBe('youtube:v1');
		expect(resultIdentity(first)).toBe('youtube:v1');
		const merged = mergeSearchResultPages(
			[first],
			[
				makeResult(),
				makeResult({
					provider: 'soundcloud',
					source_id: '42',
					merge_key: 'soundcloud:42',
					title: 'Another song',
					artist: 'Another artist',
					duration_secs: 180
				})
			]
		);
		expect(merged.added).toBe(1);
		expect(merged.items.map((item) => item.provider)).toEqual(['youtube', 'soundcloud']);
		expect(
			mergeSearchResultPages(
				[first],
				[makeResult({ provider: 'soundcloud', source_id: '99', merge_key: 'soundcloud:99' })]
			).added
		).toBe(0);
	});

	it('normalizes sources and derives availability badges', () => {
		const item = makeResult({
			sources: [
				{
					provider: 'soundcloud',
					source_id: '42',
					cached: true,
					origin: 'cache',
					quality: null
				},
				{
					provider: 'youtube',
					source_id: 'v1',
					cached: false,
					origin: null,
					quality: null
				}
			]
		});
		expect(resultSources(item)[0]?.provider).toBe('youtube');
		expect(resultBadgeState(item)).toEqual({ cached: false, local: false, origin: null });
		expect(
			resultBadgeState(item, {
				provider: 'soundcloud',
				source_id: '42',
				cached: true,
				origin: 'cache',
				quality: null
			})
		).toEqual({ cached: true, local: false, origin: 'cache' });
	});

	it('sanitizes suggestions and groups albums via shared search logic', () => {
		const suggestions = normalizeSuggestions({
			suggestions: [
				{
					kind: 'artist',
					text: 'Artist',
					provider: 'youtube',
					icon_url: 'https://evil.example/x.png'
				},
				'Search query',
				{ kind: 'query', text: 'Search query' }
			]
		});
		expect(suggestions).toHaveLength(2);
		expect(suggestions[0]).toMatchObject({
			kind: 'artist',
			text: 'Artist',
			provider: 'youtube',
			icon_url: null
		});
		expect(suggestions[1]).toMatchObject({ kind: 'query', text: 'Search query' });

		const rows = groupSearchResultRows([
			makeResult({ title: 'One', album: 'Record', artist: 'Artist', year: 2020 }),
			makeResult({
				title: 'Two',
				source_id: 'v2',
				merge_key: 'youtube:v2',
				album: 'Record',
				artist: 'Artist',
				year: 2020
			})
		]);
		expect(rows).toHaveLength(1);
		expect(rows[0]?.kind).toBe('album');
		expect(rows[0]?.items).toHaveLength(2);
	});

	it('maps structured errors and formats bytes/like counts with shared helpers', () => {
		expect(structuredErrorCode('{"code":"cursor_expired"}')).toBe('cursor_expired');
		expect(isCursorExpiredError('search session expired')).toBe(true);
		expect(isCursorExpiredError('network down')).toBe(false);
		expect(formatByteSize(0)).toBe('0 B');
		expect(formatByteSize(1536)).toBe('2 KB');
		expect(formatByteSize(1_048_576)).toBe('1.0 MB');
		expect(formatByteSize(-1)).toBe('—');
		expect(formatByteSize(Number.NaN, 'n/a')).toBe('n/a');
		expect(trackLikeCount({ like_count: 2.9 })).toBe(2);
		expect(trackLikeCount({ like_count: -3 })).toBe(0);
		expect(trackLikeCount({})).toBe(0);
	});
});

describe('host label and local quality helpers', () => {
	it('keeps the Host badge label permanently fixed', () => {
		expect(resolveHostLabel(null, null)).toBe('Host');
		expect(
			resolveHostLabel({ host_label: 'Custom' } as never, { host_label: 'Custom' } as never)
		).toBe('Host');
	});

	it('builds structured local quality metadata with bit depth and sample rate', () => {
		const quality = localTrackQuality({
			key: 'local:1',
			provider: 'local',
			source_id: '1',
			title: 'Track',
			artist: null,
			duration_secs: 180,
			cached: true,
			origin: 'folder',
			folder_id: 'f',
			folder_name: 'Music',
			file_name: 'track.flac',
			added_at_secs: 1,
			file_size: 100,
			analysis_state: 'done',
			analysis_stage: null,
			analysis_progress: null,
			analysis_error: null,
			analysis_source: 'local',
			bpm: null,
			bpm_raw: null,
			bpm_confidence: null,
			musical_key: null,
			key_camelot: null,
			intro_energy: null,
			outro_energy: null,
			vocal_score: null,
			rms_dbfs: null,
			peak_dbfs: null,
			style_tags: [],
			confidence: 0,
			analyzed_at_secs: null,
			format: 'flac',
			bitrate_kbps: 1000,
			sample_rate_hz: 96000,
			bit_depth: 24,
			channels: 2
		});
		expect(quality).toMatchObject({
			tier: 'lossless',
			codec: 'flac',
			container: 'flac',
			bitrate_kbps: 1000,
			sample_rate_hz: 96000,
			bit_depth: 24,
			channels: 2
		});
	});
});
