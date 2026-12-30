import type { MessageKey } from '../i18n';

export type NotificationCategory = 'guest_presence' | 'skip_votes' | 'likes' | 'queue';
export type NotificationTone = 'info' | 'success' | 'warning' | 'error';
export type NotificationCategoryFilter = 'all' | NotificationCategory;

export interface NotificationLike {
	id: string;
	event_id?: number | null;
	category: NotificationCategory | string;
	kind?: string | null;
	group_key?: string | null;
	title: string;
	detail?: string | null;
	tone?: NotificationTone | string | null;
	timestamp_secs?: number | null;
	read?: boolean;
	count?: number | null;
	muted?: boolean;
}

export interface NotificationGroup<T extends NotificationLike = NotificationLike> {
	category: NotificationCategory;
	labelKey: MessageKey;
	items: T[];
	unreadCount: number;
}

export interface NotificationFilter {
	category?: NotificationCategoryFilter;
	unreadOnly?: boolean;
	includeMuted?: boolean;
	query?: string;
}

export interface ToastLike {
	id?: string | number;
	tone?: string;
	title?: string;
	detail?: string;
}

export const NOTIFICATION_CATEGORIES: readonly NotificationCategory[] = [
	'guest_presence',
	'skip_votes',
	'likes',
	'queue'
];

export function normalizeNotificationCategory(value: unknown): NotificationCategory {
	const raw = typeof value === 'string' ? value.trim().toLowerCase() : '';
	if (raw === 'guest_presence' || raw === 'skip_votes' || raw === 'likes' || raw === 'queue') {
		return raw;
	}
	return 'guest_presence';
}

export function notificationCategoryKey(category: string): MessageKey {
	switch (category) {
		case 'guest_presence':
			return 'notifications.category.guest_presence';
		case 'skip_votes':
			return 'notifications.category.skip_votes';
		case 'likes':
			return 'notifications.category.likes';
		case 'queue':
			return 'notifications.category.queue';
		default:
			return 'notifications.category.other';
	}
}

export function notificationCategoryLabel(category: string): string {
	switch (category) {
		case 'guest_presence':
			return 'Guest presence';
		case 'skip_votes':
			return 'Skip votes';
		case 'likes':
			return 'Likes';
		case 'queue':
			return 'Queue & auto-fill';
		default:
			return 'Other';
	}
}

/** Sorts notifications newest-first, stable by event_id/id on equal timestamps. */
export function sortNotifications<T extends NotificationLike>(
	items: readonly T[],
	order: 'newest' | 'oldest' = 'newest'
): T[] {
	const sorted = [...items];
	sorted.sort((left, right) => {
		const leftTime = typeof left.timestamp_secs === 'number' ? left.timestamp_secs : 0;
		const rightTime = typeof right.timestamp_secs === 'number' ? right.timestamp_secs : 0;
		if (leftTime !== rightTime)
			return order === 'newest' ? rightTime - leftTime : leftTime - rightTime;
		const leftEvent = typeof left.event_id === 'number' ? left.event_id : 0;
		const rightEvent = typeof right.event_id === 'number' ? right.event_id : 0;
		if (leftEvent !== rightEvent)
			return order === 'newest' ? rightEvent - leftEvent : leftEvent - rightEvent;
		return String(left.id).localeCompare(String(right.id));
	});
	return sorted;
}

export function filterNotifications<T extends NotificationLike>(
	items: readonly T[],
	filter: NotificationFilter = {}
): T[] {
	const query = filter.query?.trim().toLowerCase() ?? '';
	return items.filter((item) => {
		if (filter.category && filter.category !== 'all' && item.category !== filter.category) {
			return false;
		}
		if (filter.unreadOnly && item.read === true) return false;
		if (!filter.includeMuted && item.muted === true) return false;
		if (query) {
			const haystack = `${item.title ?? ''} ${item.detail ?? ''}`.toLowerCase();
			if (!haystack.includes(query)) return false;
		}
		return true;
	});
}

/**
 * Coalesces notifications sharing a group key/kind/category: the newest entry wins,
 * counts are summed and unread state stays unread if any entry was unread.
 */
export function coalesceNotifications<T extends NotificationLike>(items: readonly T[]): T[] {
	const sorted = sortNotifications(items, 'newest');
	const seen = new Map<string, T>();
	const result: T[] = [];
	for (const item of sorted) {
		const key =
			typeof item.group_key === 'string' && item.group_key
				? `${item.category}|${item.kind ?? ''}|${item.group_key}`
				: null;
		if (!key) {
			result.push(item);
			continue;
		}
		const existing = seen.get(key);
		if (!existing) {
			seen.set(key, item);
			result.push(item);
			continue;
		}
		const mergedCount =
			(typeof existing.count === 'number' ? existing.count : 1) +
			(typeof item.count === 'number' && item.count > 0 ? item.count : 1);
		const merged: T = {
			...existing,
			count: mergedCount,
			read: Boolean(existing.read) && Boolean(item.read)
		};
		const index = result.findIndex((entry) => entry.id === existing.id);
		if (index >= 0) result[index] = merged;
		seen.set(key, merged);
	}
	return result;
}

export function groupNotifications<T extends NotificationLike>(
	items: readonly T[]
): NotificationGroup<T>[] {
	const sorted = sortNotifications(items, 'newest');
	const groups = new Map<NotificationCategory, T[]>();
	const ordered: NotificationCategory[] = [];
	for (const item of sorted) {
		const category = normalizeNotificationCategory(item.category);
		const list = groups.get(category);
		if (list) {
			list.push(item);
		} else {
			groups.set(category, [item]);
			ordered.push(category);
		}
	}
	return ordered.map((category) => {
		const groupItems = groups.get(category) ?? [];
		return {
			category,
			labelKey: notificationCategoryKey(category),
			items: groupItems,
			unreadCount: groupItems.filter((item) => !item.read).length
		};
	});
}

export function unreadCount(items: readonly NotificationLike[]): number {
	return items.filter((item) => !item.read).length;
}

/** Stable key for the one-shot skip-vote notice. */
export function skipNoticeKey(
	playbackId: string | null | undefined,
	participantId?: string | null,
	requestedBy?: string | null
): string {
	const playback = typeof playbackId === 'string' ? playbackId.trim() : '';
	if (!playback) return '';
	return `${participantId || 'guest'}|${playback}|${requestedBy || 'host'}`;
}

/**
 * Returns true only the first time an open skip vote is observed for a playback/requester.
 * Accepts either the full key or a plain playback id stored previously.
 */
export function shouldShowSkipNotice(
	seen: string | ReadonlySet<string> | readonly string[] | null | undefined,
	playbackIdOrKey: string
): boolean {
	const key = typeof playbackIdOrKey === 'string' ? playbackIdOrKey.trim() : '';
	if (!key) return false;
	if (!seen) return true;
	if (typeof seen === 'string') return seen.trim() !== key;
	if (Array.isArray(seen)) return !seen.includes(key);
	if (seen instanceof Set) return !seen.has(key);
	return true;
}

export const DEFAULT_MAX_TOASTS = 3;

/** Keeps only the newest `max` toasts (stable order of the retained slice). */
export function capToasts<T>(toasts: readonly T[], max = DEFAULT_MAX_TOASTS): T[] {
	if (!Number.isFinite(max) || max <= 0) return [];
	return toasts.slice(-Math.floor(max));
}

/** Truncates and cleans toast text, returning undefined for empty values. */
export function cleanToastText(value: unknown, maxChars: number): string | undefined {
	if (typeof value !== 'string') return undefined;
	const clean = value
		.replace(/[\u0000-\u001f\u007f]+/g, ' ')
		.replace(/\s+/g, ' ')
		.trim();
	if (!clean) return undefined;
	const chars = Array.from(clean);
	if (chars.length <= maxChars) return chars.join('');
	return `${chars
		.slice(0, Math.max(1, maxChars - 1))
		.join('')
		.trimEnd()}…`;
}

export const SKIP_NOTICE_TIMEOUT_MS = 12000;
