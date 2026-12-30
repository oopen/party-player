import type { MessageKey } from '../i18n';
import type { QualityInfoLike } from '../search/normalize';
import { cleanText, normalizeProvider, providerLabel } from '../format';

export type QueueButtonState = 'idle' | 'submitting' | 'queued' | 'playing';

export interface ProposalLike {
	participant?: string | null;
	display_name?: string | null;
	proposal_id?: string | null;
	title?: string | null;
	submitted_seq?: number | null;
	provider?: string | null;
	source_id?: string | null;
	artist?: string | null;
	cached?: boolean;
	origin?: string | null;
	round?: number | null;
	bpm?: number | null;
	style_tags?: string[];
	auto_filled?: boolean;
	participant_name?: string | null;
	quality?: QualityInfoLike | null;
}

export interface PlaybackLike {
	playback_id?: string | null;
	round?: number | null;
	participant?: string | null;
	display_name?: string | null;
	title?: string | null;
	provider?: string | null;
	source_id?: string | null;
	artist?: string | null;
	cached?: boolean;
	origin?: string | null;
	like_count?: number | null;
	liked_by?: string[];
	auto_filled?: boolean;
	quality?: QualityInfoLike | null;
}

export interface SnapshotLike {
	current_playback?: PlaybackLike | null;
	pending_proposals?: ProposalLike[] | null;
	members?: Array<{ participant?: string | null; display_name?: string | null }> | null;
}

export interface QueueRoundGroup<T extends ProposalLike = ProposalLike> {
	round: number;
	items: T[];
	count: number;
	isCurrent: boolean;
}

export function proposalKey(proposal: ProposalLike, fallbackIndex = 0): string {
	if (typeof proposal.proposal_id === 'string' && proposal.proposal_id) {
		return `item:${proposal.proposal_id}`;
	}
	const participant = proposal.participant ?? '';
	const round = proposal.round ?? 1;
	const seq = proposal.submitted_seq ?? fallbackIndex;
	return `item:${participant}:${round}:${seq}`;
}

/** Groups pending proposals by sliding round, preserving first-seen round order. */
export function groupQueueByRound<T extends ProposalLike>(
	proposals: readonly T[],
	currentRound?: number | null
): QueueRoundGroup<T>[] {
	const groups = new Map<number, T[]>();
	for (const proposal of proposals) {
		if (!proposal) continue;
		const round =
			typeof proposal.round === 'number' && Number.isFinite(proposal.round)
				? Math.max(1, Math.floor(proposal.round))
				: 1;
		const items = groups.get(round);
		if (items) items.push(proposal);
		else groups.set(round, [proposal]);
	}
	const effectiveCurrent =
		typeof currentRound === 'number' && Number.isFinite(currentRound)
			? currentRound
			: (groups.keys().next().value ?? null);
	const result: QueueRoundGroup<T>[] = [];
	for (const [round, items] of groups) {
		result.push({
			round,
			items,
			count: items.length,
			isCurrent: effectiveCurrent != null && round === effectiveCurrent
		});
	}
	return result;
}

export interface QueueCounts {
	total: number;
	byRound: Array<{ round: number; count: number }>;
	participants: number;
}

export function queueCounts(proposals: readonly ProposalLike[]): QueueCounts {
	const groups = groupQueueByRound(proposals);
	const participants = new Set<string>();
	for (const proposal of proposals) {
		if (proposal?.participant) participants.add(proposal.participant);
	}
	return {
		total: proposals.length,
		byRound: groups.map((group) => ({ round: group.round, count: group.count })),
		participants: participants.size
	};
}

export function isUpNextProposal(
	proposal: ProposalLike,
	proposals: readonly ProposalLike[]
): boolean {
	const first = proposals[0];
	if (!first) return false;
	if (first === proposal) return true;
	if (
		typeof first.proposal_id === 'string' &&
		first.proposal_id &&
		first.proposal_id === proposal.proposal_id
	) {
		return true;
	}
	if (typeof first.submitted_seq === 'number' && typeof proposal.submitted_seq === 'number') {
		return (
			first.submitted_seq === proposal.submitted_seq && first.participant === proposal.participant
		);
	}
	return false;
}

export type QueueTurnState = 'next' | 'in_round' | 'in_mix' | 'rolling' | 'setup' | 'empty';

export interface QueueTurnInfo {
	state: QueueTurnState;
	round: number | null;
	tracksAhead: number;
	isNext: boolean;
	titleKey: MessageKey;
	subtitleKey: MessageKey;
	params: Record<string, string | number>;
}

/** Mirrors the guest "turn" card copy using i18n keys instead of hardcoded strings. */
export function deriveTurnInfo(options: {
	participantId?: string | null;
	proposals: readonly ProposalLike[];
	playback?: PlaybackLike | null;
	currentRound?: number | null;
}): QueueTurnInfo {
	const { participantId, proposals, playback, currentRound } = options;
	const myIndex = participantId
		? proposals.findIndex((proposal) => proposal?.participant === participantId)
		: -1;
	const mine = myIndex >= 0 ? proposals[myIndex] : null;
	const round =
		typeof currentRound === 'number' && Number.isFinite(currentRound) ? currentRound : null;
	if (myIndex === 0 && mine) {
		return {
			state: 'next',
			round: mine.round ?? round,
			tracksAhead: 0,
			isNext: true,
			titleKey: 'turn.nextTitle',
			subtitleKey: playback ? 'turn.nextSubtitle' : 'turn.nextSubtitleEmpty',
			params: {}
		};
	}
	if (mine) {
		const myRound = typeof mine.round === 'number' ? mine.round : round;
		return {
			state: myRound != null ? 'in_round' : 'in_mix',
			round: myRound ?? null,
			tracksAhead: myIndex,
			isNext: false,
			titleKey: myRound != null ? 'turn.inRoundTitle' : 'turn.inMixTitle',
			subtitleKey: myIndex === 1 ? 'turn.aheadOne' : 'turn.aheadMany',
			params: myRound != null ? { round: myRound, count: myIndex } : { count: myIndex }
		};
	}
	if (playback) {
		return {
			state: 'rolling',
			round,
			tracksAhead: 0,
			isNext: false,
			titleKey: round != null ? 'turn.rollingTitle' : 'turn.rollingTitleGeneric',
			subtitleKey: 'turn.rollingSubtitle',
			params: round != null ? { round } : {}
		};
	}
	if (proposals.length > 0) {
		return {
			state: 'setup',
			round: null,
			tracksAhead: 0,
			isNext: false,
			titleKey: 'turn.setupTitle',
			subtitleKey: 'turn.setupSubtitle',
			params: {}
		};
	}
	return {
		state: 'empty',
		round: null,
		tracksAhead: 0,
		isNext: false,
		titleKey: 'turn.emptyTitle',
		subtitleKey: 'turn.emptySubtitle',
		params: {}
	};
}

export function proposalQueueKey(provider: unknown, sourceId: unknown): string {
	const providerKey = normalizeProvider(provider, sourceId);
	const id = typeof sourceId === 'string' ? sourceId.trim() : '';
	return `${providerKey}:${id}`;
}

export function authoritativeQueuedStatuses(
	snapshot: SnapshotLike | null | undefined
): Record<string, 'queued' | 'playing'> {
	const statuses: Record<string, 'queued' | 'playing'> = {};
	if (!snapshot) return statuses;
	for (const proposal of snapshot.pending_proposals ?? []) {
		if (!proposal) continue;
		const provider = normalizeProvider(proposal.provider, proposal.source_id);
		const sourceId = typeof proposal.source_id === 'string' ? proposal.source_id.trim() : '';
		if (!sourceId) continue;
		statuses[`${provider}:${sourceId}`] = 'queued';
	}
	const current = snapshot.current_playback;
	if (current) {
		const provider = normalizeProvider(current.provider, current.source_id);
		const sourceId = typeof current.source_id === 'string' ? current.source_id.trim() : '';
		if (sourceId) statuses[`${provider}:${sourceId}`] = 'playing';
	}
	return statuses;
}

export function deriveQueueState(
	provider: string | null | undefined,
	sourceId: string | null | undefined,
	snapshot: SnapshotLike | null | undefined,
	submittingKeys?: ReadonlySet<string> | null
): QueueButtonState {
	if (!provider || !sourceId) return 'idle';
	const key = proposalQueueKey(provider, sourceId);
	const statuses = authoritativeQueuedStatuses(snapshot);
	const authoritative = statuses[key];
	if (authoritative === 'playing' || authoritative === 'queued') return authoritative;
	if (submittingKeys?.has(key)) return 'submitting';
	return 'idle';
}

export function queueTrackLabel(proposal: ProposalLike): string {
	return cleanText(proposal.title) || 'Untitled';
}

export function queueHostLabel(snapshot: SnapshotLike | null | undefined): string {
	return cleanText((snapshot as { host_label?: unknown } | null)?.host_label) || 'Host';
}

export function queueProviderLabel(proposal: ProposalLike): string {
	return providerLabel(normalizeProvider(proposal.provider, proposal.source_id));
}
