import { describe, expect, it } from 'vitest';
import {
	QUALITY_LEVELS,
	bestQualityFromList,
	clearArtistFilter,
	detectMediaUrl,
	filterSearchResults,
	formatSampleRateHz,
	isSupportedMediaUrl,
	normalizeQualityInfo,
	parseMediaUrl,
	qualityColorClass,
	qualityDescription,
	qualityLabel,
	qualityLevel,
	qualityLevelDescription,
	qualityLevelLabel,
	searchProviderCounts,
	searchResultVisibility,
	selectArtistFilter,
	type SearchResultLike
} from '../src';

const item = (overrides: Partial<SearchResultLike> = {}): SearchResultLike => ({
	provider: 'youtube',
	source_id: 'yt-1',
	title: 'Track',
	artist: 'Artist',
	duration_secs: 180,
	...overrides
});

describe('quality metadata and color levels', () => {
	it('normalizes new fields with deterministic bounds validation', () => {
		expect(
			normalizeQualityInfo({
				tier: 'lossless',
				codec: 'FLAC',
				bit_depth: 23.6,
				sample_rate_hz: 96000.4,
				channels: 2
			})
		).toEqual({
			tier: 'lossless',
			codec: 'flac',
			container: null,
			bitrate_kbps: null,
			protocol: null,
			sample_rate_hz: 96000,
			bit_depth: 24,
			channels: 2
		});
		expect(
			normalizeQualityInfo({
				tier: 'unknown',
				bit_depth: 0,
				channels: 99,
				sample_rate_hz: 9_000_000,
				bitrate_kbps: -5
			})
		).toBeNull();
		expect(normalizeQualityInfo(null)).toBeNull();
		expect(formatSampleRateHz(44100)).toBe('44.1 kHz');
		expect(formatSampleRateHz(96000)).toBe('96 kHz');
		expect(formatSampleRateHz(0)).toBe('');
	});

	it('classifies lossless, weighted lossy thresholds, tiers and unknown deterministically', () => {
		expect(QUALITY_LEVELS).toEqual(['red', 'orange', 'yellow', 'green', 'unknown']);
		expect(qualityLevel(null)).toBe('unknown');
		expect(qualityLevel({})).toBe('unknown');
		expect(qualityLevel({ tier: 'lossless' })).toBe('green');
		expect(qualityLevel({ codec: 'FLAC' })).toBe('green');
		expect(qualityLevel({ codec: 'alac' })).toBe('green');
		expect(qualityLevel({ codec: 'pcm', container: 'wav' })).toBe('green');
		expect(qualityLevel({ codec: 'aiff' })).toBe('green');
		expect(qualityLevel({ bit_depth: 24, sample_rate_hz: 96000 })).toBe('green');

		expect(qualityLevel({ codec: 'opus', bitrate_kbps: 128 })).toBe('green');
		expect(qualityLevel({ codec: 'aac', bitrate_kbps: 160 })).toBe('green');
		expect(qualityLevel({ codec: 'mp3', bitrate_kbps: 192 })).toBe('green');
		expect(qualityLevel({ codec: 'aac', bitrate_kbps: 128 })).toBe('yellow');
		expect(qualityLevel({ codec: 'mp3', bitrate_kbps: 160 })).toBe('yellow');
		expect(qualityLevel({ codec: 'aac', bitrate_kbps: 96 })).toBe('orange');
		expect(qualityLevel({ codec: 'mp3', bitrate_kbps: 128 })).toBe('orange');
		expect(qualityLevel({ codec: 'aac', bitrate_kbps: 64 })).toBe('red');
		expect(qualityLevel({ tier: 'high' })).toBe('green');
		expect(qualityLevel({ tier: 'medium' })).toBe('yellow');
		expect(qualityLevel({ tier: 'low' })).toBe('orange');
		expect(qualityLevel({ codec: 'mp3' })).toBe('yellow');
	});

	it('formats labels, descriptions and color classes with format details', () => {
		expect(
			qualityLabel({ tier: 'lossless', codec: 'flac', bit_depth: 24, sample_rate_hz: 96000 })
		).toBe('FLAC · 24-bit · 96 kHz');
		expect(qualityLabel({ codec: 'opus', bitrate_kbps: 160 })).toBe('Opus · 160 kbps');
		expect(qualityLabel({ codec: 'aac', bitrate_kbps: 128, container: 'm4a' })).toBe(
			'AAC · 128 kbps · M4A'
		);
		expect(qualityLabel({ tier: 'lossless', codec: 'pcm', container: 'wav' })).toBe('WAV');
		expect(
			qualityLabel({
				tier: 'lossless',
				codec: 'alac',
				container: 'm4a',
				bit_depth: 16,
				sample_rate_hz: 44100
			})
		).toBe('ALAC · 16-bit · 44.1 kHz · M4A');
		expect(qualityLabel({ codec: 'aac', bitrate_kbps: 128, protocol: 'hls' })).toBe(
			'HLS AAC · 128 kbps'
		);
		expect(qualityLabel(null)).toBe('');
		expect(qualityColorClass({ codec: 'flac' })).toContain('emerald');
		expect(qualityColorClass('yellow')).toContain('amber');
		expect(qualityColorClass('orange')).toContain('orange');
		expect(qualityColorClass({ codec: 'aac', bitrate_kbps: 64 })).toContain('rose');
		expect(qualityColorClass({})).toContain('text-white/65');
		expect(qualityLevelLabel('green')).toBe('High quality');
		expect(qualityLevelDescription('red')).toContain('low-bitrate');
		expect(
			qualityDescription({ tier: 'lossless', codec: 'flac', bit_depth: 24, sample_rate_hz: 96000 })
		).toContain('FLAC · 24-bit · 96 kHz');
	});

	it('breaks quality ties with bit depth and sample rate', () => {
		const cd = { tier: 'lossless', codec: 'flac', bit_depth: 16, sample_rate_hz: 44100 };
		const hiRes = { tier: 'lossless', codec: 'flac', bit_depth: 24, sample_rate_hz: 96000 };
		expect(bestQualityFromList([cd, hiRes])).toBe(hiRes);
		expect(bestQualityFromList([hiRes, cd])).toBe(hiRes);
		expect(bestQualityFromList([{ codec: 'aac', bitrate_kbps: 128 }])).toEqual({
			codec: 'aac',
			bitrate_kbps: 128
		});
		expect(bestQualityFromList([null, undefined, {}])).toBeNull();
	});
});

describe('media URL detection', () => {
	it('recognizes allowlisted YouTube and SoundCloud track URLs', () => {
		expect(detectMediaUrl('https://www.youtube.com/watch?v=dQw4w9WgXcQ')).toEqual({
			provider: 'youtube',
			url: 'https://www.youtube.com/watch?v=dQw4w9WgXcQ'
		});
		expect(detectMediaUrl('https://youtu.be/dQw4w9WgXcQ')).toEqual({
			provider: 'youtube',
			url: 'https://www.youtube.com/watch?v=dQw4w9WgXcQ'
		});
		expect(detectMediaUrl('http://music.youtube.com/watch?v=dQw4w9WgXcQ')?.url).toBe(
			'https://www.youtube.com/watch?v=dQw4w9WgXcQ'
		);
		expect(detectMediaUrl('https://youtube.com/shorts/dQw4w9WgXcQ')?.provider).toBe('youtube');
		expect(detectMediaUrl('https://soundcloud.com/artist-one/modern-track')).toEqual({
			provider: 'soundcloud',
			url: 'https://soundcloud.com/artist-one/modern-track'
		});
		expect(detectMediaUrl('https://on.soundcloud.com/abc123')?.provider).toBe('soundcloud');
		expect(detectMediaUrl('Check this out: https://youtu.be/dQw4w9WgXcQ!')).toEqual({
			provider: 'youtube',
			url: 'https://www.youtube.com/watch?v=dQw4w9WgXcQ'
		});
		expect(parseMediaUrl('youtu.be/dQw4w9WgXcQ')?.provider).toBe('youtube');
		expect(detectMediaUrl('listen: soundcloud.com/artist-one/modern-track')?.provider).toBe(
			'soundcloud'
		);
		expect(detectMediaUrl('evil-youtube.com/watch?v=dQw4w9WgXcQ')).toBeNull();
		expect(isSupportedMediaUrl('https://soundcloud.com/artist-one/modern-track')).toBe(true);
	});

	it('rejects arbitrary hosts, unsafe schemes, credentials and non-track paths', () => {
		expect(detectMediaUrl('https://example.com/watch?v=dQw4w9WgXcQ')).toBeNull();
		expect(detectMediaUrl('https://youtube.com.evil.test/watch?v=dQw4w9WgXcQ')).toBeNull();
		expect(detectMediaUrl('javascript:alert(1)')).toBeNull();
		expect(detectMediaUrl('https://user:pass@youtube.com/watch?v=dQw4w9WgXcQ')).toBeNull();
		expect(detectMediaUrl('https://youtube.com/playlist?list=PL123')).toBeNull();
		expect(detectMediaUrl('https://soundcloud.com/artist-one')).toBeNull();
		expect(detectMediaUrl('https://soundcloud.com/artist-one/sets/album')).toBeNull();
		expect(detectMediaUrl('https://soundcloud.com/discover/track')).toBeNull();
		expect(detectMediaUrl('not a link')).toBeNull();
	});
});

describe('search workspace filters and artist selection', () => {
	const results: SearchResultLike[] = [
		item({ source_id: 'a', duration_secs: 119 }),
		item({ source_id: 'b', duration_secs: 120, provider: 'soundcloud', artist: 'Other' }),
		item({
			source_id: 'c',
			duration_secs: 60,
			sources: [{ provider: 'soundcloud', source_id: 'sc-1' }]
		}),
		item({ source_id: 'd', duration_secs: 400 })
	];

	it('filters by provider and duration with hidden counts', () => {
		const visibility = searchResultVisibility(results, {
			provider: 'soundcloud',
			durationFilterEnabled: true,
			durationFilterMinutes: 2
		});
		expect(visibility.visible.map((entry) => entry.source_id)).toEqual(['c']);
		expect(visibility.durationFiltered.map((entry) => entry.source_id)).toEqual(['a', 'c']);
		expect(visibility.hidden).toBe(3);
		expect(visibility.hiddenByDuration).toBe(2);
		expect(
			filterSearchResults(results, { provider: 'youtube' }).map((entry) => entry.source_id)
		).toEqual(['a', 'c', 'd']);
		expect(filterSearchResults(results).map((entry) => entry.source_id)).toEqual([
			'a',
			'b',
			'c',
			'd'
		]);
		expect(
			searchProviderCounts(results, { durationFilterEnabled: true, durationFilterMinutes: 2 })
		).toEqual({ all: 2, youtube: 2, soundcloud: 1 });
	});

	it('normalizes artist selection and supports clearing', () => {
		expect(selectArtistFilter('  Daft   Punk  ', 'YouTube')).toEqual({
			artist: 'Daft Punk',
			provider: 'youtube'
		});
		expect(selectArtistFilter('Justice', 'other')).toEqual({
			artist: 'Justice',
			provider: null
		});
		expect(selectArtistFilter('   ')).toEqual(clearArtistFilter());
		expect(clearArtistFilter()).toEqual({ artist: null, provider: null });
	});
});
