export interface LikeablePlayback {
	provider?: string | null;
	source_id?: string | null;
	like_count?: number | null;
	liked_by?: string[] | null;
}

export interface OptimisticLikeState {
	like_count: number;
	liked_by: string[];
}

export interface OptimisticLikeResult<T extends LikeablePlayback> {
	playback: T;
	previous: OptimisticLikeState;
	liked: boolean;
}

export function likeKey(
	provider: string | null | undefined,
	sourceId: string | null | undefined
): string {
	return `${String(provider ?? '')
		.trim()
		.toLowerCase()}:${String(sourceId ?? '').trim()}`;
}

export function likeCount(playback: LikeablePlayback | null | undefined): number {
	if (
		!playback ||
		typeof playback.like_count !== 'number' ||
		!Number.isFinite(playback.like_count)
	) {
		return 0;
	}
	return Math.max(0, Math.floor(playback.like_count));
}

export function likedByList(playback: LikeablePlayback | null | undefined): string[] {
	if (!playback || !Array.isArray(playback.liked_by)) return [];
	return playback.liked_by.filter((id): id is string => typeof id === 'string' && id.length > 0);
}

export function isLikedBy(
	playback: LikeablePlayback | null | undefined,
	participantId: string | null | undefined
): boolean {
	if (!participantId) return false;
	return likedByList(playback).includes(participantId);
}

export function likeCountLabel(
	count: number,
	labels?: { zero?: string; one?: string; many?: string }
): string {
	const safe =
		typeof count === 'number' && Number.isFinite(count) ? Math.max(0, Math.floor(count)) : 0;
	if (safe === 0) return labels?.zero ?? 'No likes yet';
	if (safe === 1) return labels?.one ?? '1 like';
	return (labels?.many ?? '{count} likes').replace('{count}', String(safe));
}

export function likeCountText(count: number): string {
	const safe =
		typeof count === 'number' && Number.isFinite(count) ? Math.max(0, Math.floor(count)) : 0;
	if (safe === 1) return '1 like';
	return `${safe} likes`;
}

/**
 * Pure optimistic toggle: flips the participant in `liked_by` and adjusts `like_count`.
 * Callers keep `previous` to roll back if the server rejects or times out.
 */
export function optimisticLike<T extends LikeablePlayback>(
	playback: T,
	participantId: string | null | undefined
): OptimisticLikeResult<T> {
	const currentList = likedByList(playback);
	const currentCount = likeCount(playback);
	const previous: OptimisticLikeState = {
		like_count: currentCount,
		liked_by: [...currentList]
	};
	if (!participantId) {
		return { playback, previous, liked: false };
	}
	const alreadyLiked = currentList.includes(participantId);
	const liked_by = alreadyLiked
		? currentList.filter((id) => id !== participantId)
		: [...currentList, participantId];
	const nextCount = Math.max(0, currentCount + (alreadyLiked ? -1 : 1));
	return {
		playback: {
			...playback,
			like_count: nextCount,
			liked_by
		},
		previous,
		liked: !alreadyLiked
	};
}

/** Restores the optimistic snapshot fields after a failed like request. */
export function rollbackOptimisticLike<T extends LikeablePlayback>(
	playback: T,
	previous: OptimisticLikeState
): T {
	return {
		...playback,
		like_count: previous.like_count,
		liked_by: [...previous.liked_by]
	};
}

export function isLikedByMe(
	playback: LikeablePlayback | null | undefined,
	participantId: string | null | undefined
): boolean {
	return isLikedBy(playback, participantId);
}
