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
import {
	artistSuggestionProviders,
	collectionActivityState,
	isCollectionPlaybackActive,
	collectionFolderScanPercent,
	collectionFolderScanState,
	collectionFolderStorageLabel,
	formatByteSize,
	localTrackQuality,
	mergeArtistSuggestions,
	mergeCollectionSnapshot,
	mergeCollectionSummary,
	mergeCollectionTrackUpdates,
	normalizeCollectionTrack,
	isStaleCollectionRevision,
	advanceCollectionRevision,
	resolveHostLabel,
	searchSuggestionPreview,
	trackLikeCount,
	type NormalizedPowerState
} from './library';
import type {
	CollectionFolder,
	CollectionSnapshot,
	CollectionTrack,
	MusicSearchResult,
	SearchSuggestion
} from './api';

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

describe('search suggestion keyboard preview', () => {
	const options = ['Artist One', 'Artist Two', 'Artist Three'];

	it('previews suggestions on ArrowDown without wrapping', () => {
		const first = searchSuggestionPreview({
			key: 'ArrowDown',
			open: false,
			activeIndex: -1,
			currentValue: 'art',
			baseValue: null,
			optionTexts: options
		});
		expect(first).toEqual({
			handled: true,
			activeIndex: 0,
			value: 'Artist One',
			baseValue: 'art'
		});
		const second = searchSuggestionPreview({
			key: 'ArrowDown',
			open: true,
			activeIndex: first.activeIndex,
			currentValue: first.value,
			baseValue: first.baseValue,
			optionTexts: options
		});
		expect(second).toEqual({
			handled: true,
			activeIndex: 1,
			value: 'Artist Two',
			baseValue: 'art'
		});
		const last = searchSuggestionPreview({
			key: 'ArrowDown',
			open: true,
			activeIndex: 2,
			currentValue: 'Artist Three',
			baseValue: 'art',
			optionTexts: options
		});
		expect(last).toEqual({
			handled: true,
			activeIndex: 2,
			value: 'Artist Three',
			baseValue: 'art'
		});
	});

	it('previews previous suggestions on ArrowUp and restores the base at index 0', () => {
		const previous = searchSuggestionPreview({
			key: 'ArrowUp',
			open: true,
			activeIndex: 2,
			currentValue: 'Artist Three',
			baseValue: 'art',
			optionTexts: options
		});
		expect(previous).toEqual({
			handled: true,
			activeIndex: 1,
			value: 'Artist Two',
			baseValue: 'art'
		});
		const restored = searchSuggestionPreview({
			key: 'ArrowUp',
			open: true,
			activeIndex: 0,
			currentValue: 'Artist One',
			baseValue: 'art',
			optionTexts: options
		});
		expect(restored).toEqual({
			handled: true,
			activeIndex: -1,
			value: 'art',
			baseValue: null
		});
	});

	it('ignores navigation without options or when closed for ArrowUp', () => {
		const noOptions = searchSuggestionPreview({
			key: 'ArrowDown',
			open: true,
			activeIndex: -1,
			currentValue: 'art',
			baseValue: null,
			optionTexts: []
		});
		expect(noOptions).toEqual({
			handled: false,
			activeIndex: -1,
			value: 'art',
			baseValue: null
		});
		const closedUp = searchSuggestionPreview({
			key: 'ArrowUp',
			open: false,
			activeIndex: 1,
			currentValue: 'art',
			baseValue: null,
			optionTexts: options
		});
		expect(closedUp).toEqual({
			handled: false,
			activeIndex: 1,
			value: 'art',
			baseValue: null
		});
		const topWithoutBase = searchSuggestionPreview({
			key: 'ArrowUp',
			open: true,
			activeIndex: -1,
			currentValue: 'art',
			baseValue: null,
			optionTexts: options
		});
		expect(topWithoutBase).toEqual({
			handled: false,
			activeIndex: -1,
			value: 'art',
			baseValue: null
		});
	});
});

describe('artist suggestion merging', () => {
	it('merges duplicate artists across providers while preserving order and flags', () => {
		const suggestions: SearchSuggestion[] = [
			{
				kind: 'artist',
				text: 'Daft Punk',
				artist: 'Daft Punk',
				provider: 'soundcloud',
				providers: ['soundcloud'],
				icon_url: null,
				cached: false,
				local: false
			},
			{
				kind: 'query',
				text: 'daft punk',
				provider: 'youtube',
				icon_url: null,
				cached: false,
				local: false
			},
			{
				kind: 'artist',
				text: ' Daft Punk ',
				artist: ' daft punk ',
				provider: 'youtube',
				providers: ['soundcloud', ' YouTube '],
				icon_url: '/api/artists/daft-punk/icon',
				cached: true,
				local: false
			},
			{
				kind: 'artist',
				text: 'Daft Punk',
				artist: 'Daft Punk',
				provider: 'local',
				providers: ['local', 'soundcloud'],
				icon_url: '/api/artists/ignored/icon',
				cached: false,
				local: true
			}
		];
		const merged = mergeArtistSuggestions(suggestions);
		expect(merged).toHaveLength(2);
		expect(merged[0]).toMatchObject({
			kind: 'artist',
			text: 'Daft Punk',
			artist: 'Daft Punk',
			provider: 'soundcloud',
			providers: ['soundcloud', 'youtube', 'local'],
			icon_url: '/api/artists/daft-punk/icon',
			cached: true,
			local: true
		});
		expect(merged[1]).toBe(suggestions[1]);
	});

	it('keeps a primary provider first and deduplicates provider labels', () => {
		expect(
			artistSuggestionProviders({
				provider: 'youtube',
				providers: ['SoundCloud', ' youtube ', '', 'local', 'LOCAL']
			})
		).toEqual(['youtube', 'soundcloud', 'local']);
		expect(artistSuggestionProviders({ provider: null, providers: [] })).toEqual([]);

		const merged = mergeArtistSuggestions([
			{
				kind: 'artist',
				text: 'Artist',
				artist: 'Artist',
				provider: null,
				providers: ['YouTube'],
				icon_url: null,
				cached: false,
				local: false
			},
			{
				kind: 'artist',
				text: 'artist',
				artist: 'artist',
				provider: 'soundcloud',
				icon_url: '/icon.png',
				cached: false,
				local: true
			}
		]);
		expect(merged).toHaveLength(1);
		expect(merged[0]).toMatchObject({
			provider: 'youtube',
			providers: ['youtube', 'soundcloud'],
			icon_url: '/icon.png',
			local: true
		});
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

function makeFolder(overrides: Partial<CollectionFolder> = {}): CollectionFolder {
	return {
		id: 'folder-1',
		name: 'Music',
		path: '/library/music',
		location_kind: 'path',
		track_count: 0,
		analyzed_count: 0,
		pending_count: 0,
		failed_count: 0,
		available: true,
		added_at_secs: 1,
		last_scanned_secs: null,
		scan_state: 'idle',
		scan_progress: null,
		...overrides
	};
}

function makeTrack(overrides: Partial<CollectionTrack> = {}): CollectionTrack {
	return {
		key: 'local:1',
		provider: 'local',
		source_id: '1',
		title: 'Track',
		artist: null,
		duration_secs: 180,
		cached: true,
		origin: 'folder',
		folder_id: 'folder-1',
		folder_name: 'Music',
		file_name: 'track.mp3',
		added_at_secs: 1,
		file_size: 100,
		analysis_state: 'unanalyzed',
		analysis_stage: null,
		analysis_progress: null,
		analysis_error: null,
		analysis_source: '',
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
		...overrides
	};
}

function makeSnapshot(overrides: Partial<CollectionSnapshot> = {}): CollectionSnapshot {
	return {
		folders: [],
		tracks: [],
		pending_count: 0,
		analyzing_count: 0,
		...overrides
	};
}

function makePower(overrides: Partial<NormalizedPowerState> = {}): NormalizedPowerState {
	return {
		available: true,
		onBattery: null,
		charging: null,
		lowBattery: null,
		powerSaver: null,
		batteryPercent: null,
		backgroundPaused: false,
		reason: null,
		...overrides
	};
}

describe('collection background activity helpers', () => {
	it('normalizes folder scan states and scan progress', () => {
		expect(collectionFolderScanState(null)).toBe('idle');
		expect(collectionFolderScanState({ scan_state: ' Scanning ' })).toBe('scanning');
		expect(collectionFolderScanState({ scan_state: 'queued' })).toBe('queued');
		expect(collectionFolderScanState({ scan_state: 'idle' })).toBe('idle');
		expect(collectionFolderScanState({ scan_state: 'unexpected' })).toBe('idle');
		expect(collectionFolderScanPercent(null)).toBeNull();
		expect(collectionFolderScanPercent({ scan_progress: null })).toBeNull();
		expect(collectionFolderScanPercent({ scan_progress: 0.456 })).toBe(46);
		expect(collectionFolderScanPercent({ scan_progress: 1.4 })).toBe(100);
		expect(collectionFolderScanPercent({ scan_progress: -0.2 })).toBe(0);
		expect(collectionFolderScanPercent({ scan_progress: Number.NaN })).toBeNull();
	});

	it('returns idle when no scan or analysis work is active', () => {
		expect(collectionActivityState(null, null, true)).toMatchObject({
			idle: true,
			phase: 'idle',
			activePhase: null,
			scanningFolders: [],
			queuedFolders: [],
			scanningFolderCount: 0,
			queuedFolderCount: 0,
			scanProgress: null,
			metadataPendingCount: 0,
			metadataProbedCount: 0,
			metadataTotalCount: 0,
			unanalyzedCount: 0,
			analyzedCount: 0,
			folderTrackCount: 0,
			pendingCount: 0,
			analyzingCount: 0,
			analysisPercent: 0,
			paused: false,
			pauseReason: null,
			pauseSource: null
		});
		const finished = collectionActivityState(
			makeSnapshot({ folders: [makeFolder({ track_count: 4, analyzed_count: 4 })] }),
			null,
			false
		);
		expect(finished).toMatchObject({
			idle: true,
			phase: 'idle',
			activePhase: null,
			analyzedCount: 4,
			folderTrackCount: 4,
			analysisPercent: 100,
			scanProgress: null,
			paused: false
		});
	});

	it('derives scanning phase with aggregated progress and queued folders', () => {
		const activity = collectionActivityState(
			makeSnapshot({
				folders: [
					makeFolder({
						id: 'a',
						name: 'Albums',
						scan_state: 'scanning',
						scan_progress: 0.25,
						track_count: 4,
						analyzed_count: 1
					}),
					makeFolder({
						id: 'b',
						name: 'Singles',
						scan_state: 'scanning',
						scan_progress: 0.75,
						track_count: 4,
						analyzed_count: 1,
						pending_count: 3
					}),
					makeFolder({ id: 'c', name: 'Later', scan_state: 'queued' })
				],
				pending_count: 3,
				analyzing_count: 1
			}),
			null,
			false
		);
		expect(activity).toMatchObject({
			idle: false,
			phase: 'scanning',
			activePhase: 'scanning',
			scanningFolders: ['Albums', 'Singles'],
			queuedFolders: ['Later'],
			scanningFolderCount: 2,
			queuedFolderCount: 1,
			scanProgress: 50,
			analyzedCount: 2,
			folderTrackCount: 8,
			pendingCount: 3,
			analyzingCount: 1,
			analysisPercent: 25,
			paused: false,
			pauseReason: null,
			pauseSource: null
		});
	});

	it('marks scan progress indeterminate when scanning folders have no progress', () => {
		const scanning = collectionActivityState(
			makeSnapshot({
				folders: [makeFolder({ scan_state: 'scanning', scan_progress: null })]
			}),
			null,
			false
		);
		expect(scanning).toMatchObject({
			idle: false,
			phase: 'scanning',
			scanningFolderCount: 1,
			scanProgress: null
		});
		const queued = collectionActivityState(
			makeSnapshot({ folders: [makeFolder({ scan_state: 'queued' })] }),
			null,
			false
		);
		expect(queued).toMatchObject({
			idle: false,
			phase: 'scanning',
			scanningFolderCount: 0,
			queuedFolderCount: 1,
			scanProgress: null
		});
	});

	it('derives analysis phase counts and clamps percentage', () => {
		const activity = collectionActivityState(
			makeSnapshot({
				folders: [makeFolder({ track_count: 10, analyzed_count: 4, pending_count: 2 })],
				pending_count: 2,
				analyzing_count: 1
			}),
			null,
			false
		);
		expect(activity).toMatchObject({
			idle: false,
			phase: 'analyzing',
			activePhase: 'analyzing',
			scanningFolderCount: 0,
			queuedFolderCount: 0,
			scanProgress: null,
			analyzedCount: 4,
			folderTrackCount: 10,
			pendingCount: 2,
			analyzingCount: 1,
			analysisPercent: 40,
			paused: false
		});
		const summary = collectionActivityState(
			makeSnapshot({
				folders: [],
				folder_track_count: 4,
				analyzed_track_count: 2,
				pending_count: 2,
				analyzing_count: 0
			}),
			null,
			false
		);
		expect(summary).toMatchObject({
			phase: 'analyzing',
			analyzedCount: 2,
			folderTrackCount: 4,
			analysisPercent: 50
		});
		const clamped = collectionActivityState(
			makeSnapshot({
				folders: [makeFolder({ track_count: 2, analyzed_count: 5 })],
				pending_count: 1
			}),
			null,
			false
		);
		expect(clamped.analysisPercent).toBe(100);
	});

	it('reports active per-track analysis progress instead of library-wide percentage', () => {
		const activity = collectionActivityState(
			makeSnapshot({
				folders: [makeFolder({ track_count: 1000, analyzed_count: 0 })],
				tracks: [
					makeTrack({
						key: 'local:active',
						source_id: 'active',
						analysis_state: 'analyzing',
						analysis_progress: 0.42
					}),
					makeTrack({ key: 'local:idle', source_id: 'idle' })
				],
				analyzing_count: 1,
				pending_count: 1
			}),
			null,
			false
		);
		expect(activity).toMatchObject({
			phase: 'analyzing',
			analyzedCount: 0,
			folderTrackCount: 1000,
			analysisPercent: 0,
			analysisProgress: 42
		});
		expect(
			collectionActivityState(
				makeSnapshot({
					folders: [makeFolder({ track_count: 1000, analyzed_count: 0 })],
					tracks: [
						makeTrack({
							key: 'local:active',
							source_id: 'active',
							analysis_state: 'analyzing',
							analysis_progress: 0.42
						})
					],
					analyzing_count: 1
				}),
				makePower({ backgroundPaused: true, reason: 'Running on battery' }),
				true
			).paused
		).toBe(false);
		const queued = collectionActivityState(
			makeSnapshot({
				tracks: [makeTrack({ analysis_state: 'pending' })],
				pending_count: 1
			}),
			null,
			false
		);
		expect(queued.analysisProgress).toBeNull();
	});

	it('reports pause from power policy or playback with reason precedence', () => {
		const active = makeSnapshot({
			folders: [makeFolder({ track_count: 4, analyzed_count: 1, pending_count: 3 })],
			pending_count: 3,
			analyzing_count: 1
		});
		const powerPaused = collectionActivityState(
			active,
			makePower({ backgroundPaused: true, reason: 'Running on battery' }),
			true
		);
		expect(powerPaused).toMatchObject({
			paused: true,
			pauseSource: 'power',
			pauseReason: 'Running on battery'
		});
		const legacyReason = collectionActivityState(
			active,
			makePower({ backgroundPaused: null, reason: 'Power saver is active' }),
			false
		);
		expect(legacyReason).toMatchObject({
			paused: true,
			pauseSource: 'power',
			pauseReason: 'Power saver is active'
		});
		const playbackPaused = collectionActivityState(
			active,
			makePower({ backgroundPaused: false, reason: null }),
			true
		);
		expect(playbackPaused).toMatchObject({
			paused: true,
			pauseSource: 'playback',
			pauseReason: null
		});
		const idleIgnored = collectionActivityState(
			makeSnapshot(),
			makePower({ backgroundPaused: true, reason: 'Running on battery' }),
			true
		);
		expect(idleIgnored).toMatchObject({
			idle: true,
			phase: 'idle',
			paused: false,
			pauseSource: null,
			pauseReason: null
		});
	});

	it('prefers scanning, then metadata, then analyzing phases', () => {
		const scanning = collectionActivityState(
			makeSnapshot({
				folders: [makeFolder({ scan_state: 'scanning', scan_progress: 0.5 })],
				folder_track_count: 5,
				metadata_pending_count: 3,
				metadata_probed_count: 2,
				pending_count: 2,
				analyzing_count: 1
			}),
			null,
			false
		);
		expect(scanning).toMatchObject({
			phase: 'scanning',
			metadataPendingCount: 3,
			pendingCount: 2,
			analyzingCount: 1
		});
		const metadata = collectionActivityState(
			makeSnapshot({
				folder_track_count: 5,
				metadata_pending_count: 3,
				metadata_probed_count: 2,
				pending_count: 2,
				analyzing_count: 1
			}),
			makePower({ backgroundPaused: true, reason: 'Running on battery' }),
			true
		);
		expect(metadata).toMatchObject({
			idle: false,
			phase: 'metadata',
			activePhase: 'metadata',
			metadataPendingCount: 3,
			metadataProbedCount: 2,
			metadataTotalCount: 5,
			pendingCount: 2,
			analyzingCount: 1,
			paused: true,
			pauseSource: 'power'
		});
		const metadataActive = collectionActivityState(
			makeSnapshot({
				folder_track_count: 5,
				metadata_pending_count: 3,
				metadata_probed_count: 2
			}),
			makePower({ backgroundPaused: false, reason: null }),
			true
		);
		expect(metadataActive).toMatchObject({
			phase: 'metadata',
			paused: false,
			pauseSource: null
		});
		const analyzing = collectionActivityState(
			makeSnapshot({
				folder_track_count: 5,
				metadata_pending_count: 0,
				metadata_probed_count: 5,
				pending_count: 2,
				analyzing_count: 1
			}),
			null,
			false
		);
		expect(analyzing).toMatchObject({
			phase: 'analyzing',
			activePhase: 'analyzing',
			metadataPendingCount: 0,
			metadataProbedCount: 5,
			metadataTotalCount: 5
		});
	});

	it('treats paused loaded playback as inactive for collection activity', () => {
		expect(isCollectionPlaybackActive({ playing: true, paused: false, preparing: false })).toBe(
			true
		);
		expect(isCollectionPlaybackActive({ playing: true, paused: true, preparing: false })).toBe(
			false
		);
		expect(isCollectionPlaybackActive({ playing: false, paused: true, preparing: true })).toBe(
			true
		);
		expect(isCollectionPlaybackActive(null)).toBe(false);
		expect(isCollectionPlaybackActive(null, { audioBusy: true })).toBe(true);
		expect(isCollectionPlaybackActive(null, { awaitingAudio: true })).toBe(true);
	});

	it('aggregates metadata counts from folders or tracks when snapshot summary is absent', () => {
		const fromFolders = collectionActivityState(
			makeSnapshot({
				folders: [
					makeFolder({
						id: 'a',
						track_count: 8,
						metadata_probed_count: 5,
						metadata_pending_count: 3
					}),
					makeFolder({
						id: 'b',
						track_count: 2,
						metadata_probed_count: 2,
						metadata_pending_count: 0
					})
				]
			}),
			null,
			false
		);
		expect(fromFolders).toMatchObject({
			phase: 'metadata',
			metadataPendingCount: 3,
			metadataProbedCount: 7,
			metadataTotalCount: 10,
			folderTrackCount: 10
		});
		const snapshotWins = collectionActivityState(
			makeSnapshot({
				folders: [
					makeFolder({
						track_count: 8,
						metadata_probed_count: 1,
						metadata_pending_count: 7
					})
				],
				metadata_probed_count: 6,
				metadata_pending_count: 2
			}),
			null,
			false
		);
		expect(snapshotWins).toMatchObject({
			phase: 'metadata',
			metadataPendingCount: 2,
			metadataProbedCount: 6,
			metadataTotalCount: 8
		});
		const fromTracks = collectionActivityState(
			makeSnapshot({
				tracks: [
					makeTrack({ key: 'local:1', source_id: '1', metadata_probed: false }),
					makeTrack({ key: 'local:2', source_id: '2', metadata_probed: true })
				]
			}),
			null,
			false
		);
		expect(fromTracks).toMatchObject({
			phase: 'metadata',
			metadataPendingCount: 1,
			metadataProbedCount: 1,
			metadataTotalCount: 2
		});
	});

	it('stays idle when only unanalyzed tracks remain', () => {
		const activity = collectionActivityState(
			makeSnapshot({
				folders: [
					makeFolder({
						track_count: 3,
						analyzed_count: 0,
						unanalyzed_count: 3
					})
				],
				tracks: [
					makeTrack({ key: 'local:1', source_id: '1' }),
					makeTrack({ key: 'local:2', source_id: '2' }),
					makeTrack({ key: 'local:3', source_id: '3' })
				],
				unanalyzed_count: 3,
				pending_count: 0,
				analyzing_count: 0
			}),
			makePower({ backgroundPaused: true, reason: 'Running on battery' }),
			true
		);
		expect(activity).toMatchObject({
			idle: true,
			phase: 'idle',
			activePhase: null,
			unanalyzedCount: 3,
			metadataPendingCount: 0,
			metadataProbedCount: 0,
			metadataTotalCount: 3,
			pendingCount: 0,
			analyzingCount: 0,
			paused: false,
			pauseSource: null
		});
	});
});

describe('collection library normalization helpers', () => {
	it('labels SAF storage volumes from tree URIs', () => {
		const tree = (id: string) => `content://com.android.externalstorage.documents/tree/${id}`;
		expect(collectionFolderStorageLabel({ path: tree('primary%3AMusic') })).toBe('internal');
		expect(collectionFolderStorageLabel({ path: tree('primary:Music') })).toBe('internal');
		expect(collectionFolderStorageLabel({ path: tree('1A2B-3C4D%3AMusic') })).toBe('sd');
		expect(collectionFolderStorageLabel({ path: tree('1a2b-3c4d:Music') })).toBe('sd');
		expect(collectionFolderStorageLabel({ path: '/library/music' })).toBeNull();
		expect(collectionFolderStorageLabel({ path: tree('cloud%3AMusic') })).toBeNull();
		expect(collectionFolderStorageLabel({ path: '' })).toBeNull();
		expect(collectionFolderStorageLabel(null)).toBeNull();
	});

	it('defaults normalized tracks with missing or unknown analysis state to unanalyzed', () => {
		expect(
			normalizeCollectionTrack({
				key: 'local:1',
				provider: 'local',
				source_id: '1',
				title: 'On demand',
				analysis_state: 'unanalyzed',
				metadata_probed: false
			})
		).toMatchObject({ analysis_state: 'unanalyzed', metadata_probed: false });
		expect(
			normalizeCollectionTrack({
				key: 'local:2',
				provider: 'local',
				source_id: '2',
				title: 'Legacy'
			})
		).toMatchObject({ analysis_state: 'unanalyzed' });
		expect(
			normalizeCollectionTrack({
				key: 'local:3',
				provider: 'local',
				source_id: '3',
				title: 'Unknown',
				analysis_state: 'mystery'
			})?.analysis_state
		).toBe('unanalyzed');
		expect(
			normalizeCollectionTrack({
				key: 'local:4',
				provider: 'local',
				source_id: '4',
				title: 'Pending',
				analysis_state: 'pending'
			})?.analysis_state
		).toBe('pending');
		expect(
			normalizeCollectionTrack({
				key: 'local:5',
				provider: 'local',
				source_id: '5',
				title: 'Done',
				analysis_state: 'done',
				metadata_probed: true
			})
		).toMatchObject({ analysis_state: 'done', metadata_probed: true });
	});

	it('merges new snapshot counts defensively when incoming fields are omitted', () => {
		const merged = mergeCollectionSnapshot(
			makeSnapshot({
				unanalyzed_count: 5,
				metadata_probed_count: 2,
				metadata_pending_count: 3
			}),
			makeSnapshot({ pending_count: 1, metadata_pending_count: 0 })
		);
		expect(merged).toMatchObject({
			pending_count: 1,
			unanalyzed_count: 5,
			metadata_probed_count: 2,
			metadata_pending_count: 0
		});
	});

	it('applies lightweight summary progress without replacing the tracks array', () => {
		const tracks = [makeTrack({ key: 'local:1', source_id: '1', metadata_probed: false })];
		const previous = makeSnapshot({
			folders: [makeFolder({ id: 'f1', track_count: 1, metadata_probed_count: 0 })],
			tracks,
			metadata_pending_count: 1
		});
		const merged = mergeCollectionSummary(previous, {
			folders: [makeFolder({ id: 'f1', track_count: 1, metadata_probed_count: 1 })],
			pending_count: 0,
			analyzing_count: 0,
			revision: 7,
			metadata_probed_count: 1,
			metadata_pending_count: 0
		});
		expect(merged?.tracks).toBe(tracks);
		expect(merged).toMatchObject({
			revision: 7,
			metadata_probed_count: 1,
			metadata_pending_count: 0
		});
		expect(merged?.folders?.[0]?.metadata_probed_count).toBe(1);
	});

	it('merges metadata deltas by key in place and appends new tracks once', () => {
		const first = makeTrack({ key: 'local:1', source_id: '1', title: 'Old' });
		const second = makeTrack({ key: 'local:2', source_id: '2', title: 'Keep' });
		const updatedFirst = makeTrack({
			key: 'local:1',
			source_id: '1',
			title: 'New',
			artist: 'Artist',
			metadata_probed: true
		});
		const added = makeTrack({ key: 'local:3', source_id: '3', title: 'Added' });
		const merged = mergeCollectionTrackUpdates(
			[first, second],
			[updatedFirst, updatedFirst, added]
		);
		expect(merged.map((track) => track.key)).toEqual(['local:1', 'local:2', 'local:3']);
		expect(merged[0]).toMatchObject({ title: 'New', artist: 'Artist', metadata_probed: true });
		expect(merged[1]).toBe(second);
		const existing = [first, second];
		const unchanged = mergeCollectionTrackUpdates(existing, [added], {
			appendMissing: false
		});
		expect(unchanged).toBe(existing);
	});

	it('guards collection events against stale revisions', () => {
		expect(isStaleCollectionRevision(4, 5)).toBe(true);
		expect(isStaleCollectionRevision(5, 5)).toBe(false);
		expect(isStaleCollectionRevision(undefined, 5)).toBe(false);
		expect(advanceCollectionRevision(7, 5)).toBe(7);
		expect(advanceCollectionRevision(4, 5)).toBe(5);
		expect(advanceCollectionRevision(undefined, 5)).toBe(5);
	});
});
