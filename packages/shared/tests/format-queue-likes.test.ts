import { describe, expect, it } from 'vitest';
import {
	artworkGradient,
	avatarGradient,
	clamp,
	clamp01,
	formatBytes,
	formatDuration,
	formatLastSeen,
	formatRelativeTime,
	formatClockTime,
	initials,
	providerLabel,
	seedIndex,
	truncate
} from '../src/format';
import {
	authoritativeQueuedStatuses,
	deriveQueueState,
	deriveTurnInfo,
	groupQueueByRound,
	isUpNextProposal,
	proposalKey,
	queueCounts,
	type ProposalLike
} from '../src/queue';
import {
	likeCount,
	likeCountLabel,
	likeKey,
	optimisticLike,
	rollbackOptimisticLike,
	isLikedBy
} from '../src/likes';
import {
	capToasts,
	coalesceNotifications,
	filterNotifications,
	groupNotifications,
	notificationCategoryLabel,
	shouldShowSkipNotice,
	skipNoticeKey,
	sortNotifications,
	type NotificationLike
} from '../src/notifications';

describe('format helpers', () => {
	it('formats durations, bytes, labels, initials and truncation', () => {
		expect(formatDuration(0)).toBe('0:00');
		expect(formatDuration(125.9)).toBe('2:05');
		expect(formatDuration(3661)).toBe('1:01:01');
		expect(formatDuration(null, { fallback: '—' })).toBe('—');
		expect(formatClockTime(new Date(2026, 0, 1, 9, 5), 'en')).toMatch(/9:05|09:05/);
		expect(formatBytes(0)).toBe('0 B');
		expect(formatBytes(2048)).toBe('2 KB');
		expect(formatBytes(1024 * 1024 * 2)).toBe('2.0 MB');
		expect(formatBytes(-1)).toBe('—');
		expect(providerLabel('youtube')).toBe('YouTube');
		expect(providerLabel('soundcloud')).toBe('SoundCloud');
		expect(providerLabel('local')).toBe('Local');
		expect(initials('Daft Punk')).toBe('DP');
		expect(initials('   ')).toBe('?');
		expect(truncate('Hello wonderful world', 10)).toBe('Hello won…');
		expect(formatLastSeen(12)).toBe('Seen 12s ago');
		expect(formatLastSeen(null)).toBe('Offline');
		expect(formatRelativeTime(new Date(Date.now() - 60_000))).toMatch(/1 minute ago|1 min/);
	});

	it('keeps deterministic gradients and clamps values', () => {
		expect(clamp(5, 0, 3)).toBe(3);
		expect(clamp01(Number.NaN)).toBe(0);
		expect(clamp01(2)).toBe(1);
		expect(seedIndex('guest', 6)).toBe(seedIndex('guest', 6));
		expect(avatarGradient('Alice')).toBe(avatarGradient('Alice'));
		expect(artworkGradient('track')).toContain('linear-gradient');
	});
});

describe('queue helpers', () => {
	const proposals: ProposalLike[] = [
		{
			participant: 'a',
			display_name: 'Alice',
			proposal_id: 'p1',
			title: 'One',
			round: 1,
			submitted_seq: 1
		},
		{
			participant: 'b',
			display_name: 'Bob',
			proposal_id: 'p2',
			title: 'Two',
			round: 2,
			submitted_seq: 2
		},
		{
			participant: 'c',
			display_name: 'Cara',
			proposal_id: 'p3',
			title: 'Three',
			round: 1,
			submitted_seq: 3
		}
	];

	it('groups by round preserving first-seen order', () => {
		const groups = groupQueueByRound(proposals, 1);
		expect(groups.map((group) => group.round)).toEqual([1, 2]);
		expect(groups[0]?.items.map((item) => item.proposal_id)).toEqual(['p1', 'p3']);
		expect(groups[0]?.isCurrent).toBe(true);
		expect(groups[1]?.isCurrent).toBe(false);
		expect(queueCounts(proposals).total).toBe(3);
		expect(proposalKey(proposals[0]!)).toBe('item:p1');
		expect(isUpNextProposal(proposals[0]!, proposals)).toBe(true);
		expect(isUpNextProposal(proposals[1]!, proposals)).toBe(false);
	});

	it('derives turn info and authoritative queue states', () => {
		const next = deriveTurnInfo({ participantId: 'a', proposals, playback: null });
		expect(next.state).toBe('next');
		expect(next.titleKey).toBe('turn.nextTitle');
		const rolling = deriveTurnInfo({
			participantId: 'z',
			proposals: [proposals[0]!],
			playback: { provider: 'youtube', source_id: 'x', title: 'Playing' },
			currentRound: 1
		});
		expect(rolling.state).toBe('rolling');
		expect(rolling.titleKey).toBe('turn.rollingTitle');
		const statuses = authoritativeQueuedStatuses({
			pending_proposals: [proposals[0]!],
			current_playback: { provider: 'youtube', source_id: 'x' }
		});
		expect(statuses['youtube:p1']).toBeUndefined();
		const snap = {
			pending_proposals: [
				{ participant: 'a', proposal_id: 'p1', title: 'One', provider: 'youtube', source_id: 'abc' }
			],
			current_playback: { provider: 'soundcloud', source_id: '123' }
		};
		expect(deriveQueueState('youtube', 'abc', snap)).toBe('queued');
		expect(deriveQueueState('soundcloud', '123', snap)).toBe('playing');
		expect(deriveQueueState('youtube', 'zzz', snap, new Set(['youtube:zzz']))).toBe('submitting');
	});
});

describe('likes helpers', () => {
	it('keys, counts and optimistically toggles likes with rollback', () => {
		expect(likeKey('YouTube', 'abc')).toBe('youtube:abc');
		const playback = {
			provider: 'youtube',
			source_id: 'abc',
			like_count: 2,
			liked_by: ['u1', 'u2']
		};
		expect(likeCount(playback)).toBe(2);
		expect(isLikedBy(playback, 'u1')).toBe(true);
		expect(likeCountLabel(1)).toBe('1 like');
		const optimistic = optimisticLike(playback, 'me');
		expect(optimistic.liked).toBe(true);
		expect(optimistic.playback.like_count).toBe(3);
		expect(optimistic.playback.liked_by).toContain('me');
		const rolled = rollbackOptimisticLike(optimistic.playback, optimistic.previous);
		expect(rolled.like_count).toBe(2);
		expect(rolled.liked_by).toEqual(['u1', 'u2']);
		const unliked = optimisticLike(optimistic.playback, 'me');
		expect(unliked.liked).toBe(false);
		expect(unliked.playback.like_count).toBe(2);
	});
});

describe('notification helpers', () => {
	const items: NotificationLike[] = [
		{
			id: 'n1',
			event_id: 1,
			category: 'likes',
			group_key: 'track-1',
			kind: 'like',
			title: 'Liked',
			timestamp_secs: 100,
			read: false,
			count: 1
		},
		{
			id: 'n2',
			event_id: 2,
			category: 'likes',
			group_key: 'track-1',
			kind: 'like',
			title: 'Liked again',
			timestamp_secs: 200,
			read: true,
			count: 1
		},
		{
			id: 'n3',
			event_id: 3,
			category: 'skip_votes',
			title: 'Skip opened',
			timestamp_secs: 150,
			read: false
		}
	];

	it('sorts, filters, groups and coalesces notifications', () => {
		expect(sortNotifications(items).map((item) => item.id)).toEqual(['n2', 'n3', 'n1']);
		expect(
			filterNotifications(items, { category: 'likes', unreadOnly: true }).map((i) => i.id)
		).toEqual(['n1']);
		expect(filterNotifications(items, { category: 'skip_votes' })).toHaveLength(1);
		const groups = groupNotifications(items);
		expect(groups[0]?.category).toBe('likes');
		expect(groups[0]?.unreadCount).toBe(1);
		expect(notificationCategoryLabel('queue')).toBe('Queue & auto-fill');
		const coalesced = coalesceNotifications(items);
		expect(coalesced[0]?.count).toBe(2);
		expect(coalesced[0]?.read).toBe(false);
	});

	it('caps toasts and dedupes one-shot skip notices', () => {
		expect(capToasts([1, 2, 3, 4], 3)).toEqual([2, 3, 4]);
		expect(capToasts([1, 2], 0)).toEqual([]);
		const key = skipNoticeKey('pb-1', 'guest-1', 'guest-2');
		expect(shouldShowSkipNotice(null, key)).toBe(true);
		expect(shouldShowSkipNotice(key, key)).toBe(false);
		expect(shouldShowSkipNotice(new Set([key]), key)).toBe(false);
		expect(shouldShowSkipNotice('', key)).toBe(true);
	});
});
