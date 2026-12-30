import { describe, expect, it } from 'vitest';
import {
	formatQualityLabel,
	isServerMessage,
	parseErrorResponse,
	parseInvite,
	parseLyrics,
	parseMe,
	parsePlayback,
	parsePresence,
	parseQualityResponse,
	parseSearchResponse,
	parseServerMessage,
	parseSessionResponse,
	parseSnapshot,
	parseSuggestions,
	parseSync,
	parseThumbnailUrl,
	parseWaveform
} from '../src/protocol';
import { computeWindow, isNearBottom } from '../src/virtual';

const snapshot = {
	party_name: 'Friday Night',
	join_policy: 'open',
	pending_joins: [{ participant: 'p1', display_name: 'Alice', sequence: 1 }],
	members: [
		{
			participant: 'host',
			display_name: 'Host',
			pending_count: 0,
			played_count: 0,
			is_host: true
		}
	],
	pending_proposals: [
		{
			participant: 'p2',
			display_name: 'Bob',
			proposal_id: 'pr1',
			title: 'One More Time',
			submitted_seq: 1,
			provider: 'youtube',
			source_id: 'abc',
			round: 1,
			artist: 'Daft Punk',
			cached: true,
			origin: 'cache'
		}
	],
	current_round: { number: 1, eligible_order: ['host', 'p2'] },
	current_playback: {
		playback_id: 'pb1',
		round: 1,
		participant: 'host',
		display_name: 'Host',
		title: 'One More Time',
		provider: 'youtube',
		source_id: 'abc',
		like_count: 2,
		liked_by: ['p2'],
		artist: 'Daft Punk'
	},
	skip: {
		playback_id: 'pb1',
		outcome: 'open',
		eligible_voters: 2,
		eligible_participants: ['host', 'p2'],
		yes_votes: 1,
		no_votes: 0,
		votes_cast: 1,
		open: true,
		requested_by: 'p2',
		requested_by_name: 'Bob'
	},
	audit: [{ sequence: 0, event: { type: 'joined' } }],
	host_label: 'DJ'
};

describe('protocol guards', () => {
	it('parses server messages and ignores malformed frames safely', () => {
		const joined = parseServerMessage(
			'{"type":"joined","participant":"p1","display_name":"Alice","pending":false,"role":"member"}'
		);
		expect(joined).toMatchObject({ type: 'joined', participant: 'p1', pending: false });
		expect(parseServerMessage('not json')).toBeNull();
		expect(parseServerMessage({ type: 'unknown' })).toBeNull();
		expect(parseServerMessage({ type: 'snapshot', data: 'bad' })).toBeNull();
		expect(parseServerMessage({ type: 'error', message: 'nope' })).toEqual({
			type: 'error',
			message: 'nope'
		});
		expect(isServerMessage({ type: 'playback', data: { playing: true } })).toBe(true);
		expect(parseServerMessage({ type: 'sync', protocol: 2, data: { snapshot: 'bad' } })).toBeNull();

		const sync = parseServerMessage({
			type: 'sync',
			protocol: 2,
			data: {
				server_instance_id: 'abc',
				snapshot,
				playback: {
					playback_id: 'pb1',
					playing: true,
					paused: false,
					preparing: false,
					position_secs: 12.5,
					duration_secs: 320,
					prepare_progress: 2
				},
				waveform: { playback_id: 'pb1', peaks: [0.1, 4, -1, 'x'] },
				presence: [{ participant: 'host', display_name: 'Host', online: true }],
				invite: {
					lan_invite_url: 'http://192.168.1.2:43123/join#tok',
					public_invite_url: null,
					lan_qr_svg: '<svg></svg>',
					public_qr_svg: null
				}
			}
		});
		expect(sync?.type).toBe('sync');
		if (sync?.type === 'sync') {
			expect(sync.data.snapshot.current_playback?.artist).toBe('Daft Punk');
			expect(sync.data.playback.prepare_progress).toBe(1);
			expect(sync.data.waveform?.peaks).toEqual([0.1, 1, 0]);
			expect(sync.data.invite.lan_qr_svg).toBe('<svg></svg>');
		}
	});

	it('sanitizes snapshots, search responses and suggestions', () => {
		const parsed = parseSnapshot({
			...snapshot,
			members: [snapshot.members[0], { participant: 42 }, null],
			pending_proposals: [...snapshot.pending_proposals, { participant: 'p3', proposal_id: 'bad' }],
			join_policy: 'weird'
		});
		expect(parsed?.join_policy).toBe('open');
		expect(parsed?.members).toHaveLength(1);
		expect(parsed?.pending_proposals).toHaveLength(1);
		expect(parsed?.host_label).toBe('DJ');

		const search = parseSearchResponse({
			results: [
				{
					provider: 'youtube',
					source_id: 'abc',
					title: '  Song  ',
					author: 'Artist',
					duration_secs: 120,
					local: false,
					sources: [{ provider: 'soundcloud', source_id: '123', cached: true }]
				},
				{ title: 'missing source' },
				null
			],
			next_cursor: 'cursor-1',
			artist_filter: 'Artist',
			duration_filter: { enabled: false, minutes: 500 }
		});
		expect(search.results).toHaveLength(1);
		expect(search.results[0]?.title).toBe('Song');
		expect(search.results[0]?.artist).toBe('Artist');
		expect(search.results[0]?.sources[0]?.provider).toBe('soundcloud');
		expect(search.duration_filter).toEqual({ enabled: false, minutes: 240 });
		expect(search.next_cursor).toBe('cursor-1');

		const suggestions = parseSuggestions({
			suggestions: [
				'daft',
				{ kind: 'artist', text: 'Daft Punk', icon_url: 'https://evil.test/x.png' },
				{ kind: 'artist', text: 'Justice', icon_url: '/api/icon/1' }
			]
		});
		expect(suggestions).toHaveLength(3);
		expect(suggestions[1]?.icon_url).toBeNull();
		expect(suggestions[2]?.icon_url).toBe('/api/icon/1');
	});

	it('parses playback, presence, invite, lyrics, session and error payloads', () => {
		expect(parsePlayback({ playing: true, position_secs: -3 })).toMatchObject({
			playing: true,
			position_secs: null
		});
		expect(parseWaveform({ playback_id: 'pb', peaks: 'nope' })).toEqual({
			playback_id: 'pb',
			peaks: []
		});
		expect(parsePresence([{ participant: 'a', display_name: 'A', online: true }])).toHaveLength(1);
		expect(parsePresence({ bad: true })).toEqual([]);
		expect(parseInvite({ lan_invite_url: '' })).toBeNull();
		expect(parseMe({ participant: 'p1' })).toEqual({ participant: 'p1' });
		expect(parseMe({})).toEqual({ participant: null });
		expect(parseSessionResponse({ ok: true })).toEqual({ ok: true });
		expect(parseErrorResponse({ ok: false, error: 'bad', code: 'invalid_query' })).toEqual({
			ok: false,
			error: 'bad',
			code: 'invalid_query'
		});
		const lyrics = parseLyrics({
			status: 'synced',
			source: 'LRCLIB',
			lines: [
				{ time_secs: 1.2, text: 'Hello' },
				{ time_secs: null, text: 'World' },
				{ time_secs: 'x', text: 42 }
			]
		});
		expect(lyrics?.status).toBe('synced');
		expect(lyrics?.lines).toHaveLength(2);
		expect(parseLyrics({ status: 'plain', lines: [] })?.status).toBe('not_found');
		expect(parseLyrics({ status: 'instrumental' })?.lines).toEqual([]);
	});

	it('parses quality results and builds safe same-origin thumbnail urls', () => {
		const parsed = parseQualityResponse({
			results: [
				{
					provider: 'youtube',
					source_id: 'abc',
					status: 'resolved',
					quality: {
						tier: 'lossless',
						codec: 'flac',
						bitrate_kbps: 1411,
						bit_depth: 24,
						sample_rate_hz: 96000,
						channels: 2
					}
				},
				{ provider: 'youtube', source_id: 'bad', status: 'resolved', quality: null }
			]
		});
		expect(parsed.results[0]?.status).toBe('resolved');
		expect(parsed.results[0]?.quality).toMatchObject({
			bit_depth: 24,
			sample_rate_hz: 96000,
			channels: 2
		});
		expect(formatQualityLabel(parsed.results[0]?.quality)).toBe('FLAC · 24-bit · 96 kHz');
		expect(parsed.results[1]?.status).toBe('unavailable');
		expect(parseThumbnailUrl('youtube', 'abc')).toBe('/api/thumbnail/youtube/abc');
		expect(parseThumbnailUrl('local', 'abc')).toBe('');
		expect(parseThumbnailUrl('soundcloud', '123:456')).toBe('/api/thumbnail/soundcloud/123%3A456');
	});
});

describe('virtual window math', () => {
	it('computes bounded windows with overscan and clamps scroll positions', () => {
		const empty = computeWindow({ itemCount: 0, rowHeight: 40, viewportHeight: 200, scrollTop: 0 });
		expect(empty).toMatchObject({ startIndex: 0, endIndex: 0, totalHeight: 0 });
		const top = computeWindow({
			itemCount: 100,
			rowHeight: 40,
			viewportHeight: 200,
			scrollTop: 0,
			overscan: 2
		});
		expect(top.startIndex).toBe(0);
		expect(top.endIndex).toBe(7);
		expect(top.totalHeight).toBe(4000);
		expect(top.visibleCount).toBe(7);
		const middle = computeWindow({
			itemCount: 100,
			rowHeight: 40,
			viewportHeight: 200,
			scrollTop: 1000,
			overscan: 2
		});
		expect(middle.startIndex).toBe(23);
		expect(middle.endIndex).toBe(32);
		expect(middle.offsetTop).toBe(920);
		const bottom = computeWindow({
			itemCount: 100,
			rowHeight: 40,
			viewportHeight: 200,
			scrollTop: 999_999,
			overscan: 0
		});
		expect(bottom.endIndex).toBe(100);
		expect(bottom.startIndex).toBe(95);
		expect(isNearBottom(800, 200, 1000, 10)).toBe(true);
		expect(isNearBottom(0, 200, 1000, 10)).toBe(false);
	});
});
