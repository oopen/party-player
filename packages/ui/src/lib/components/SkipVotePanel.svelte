<script lang="ts">
	import type { SkipVoteChoice } from '@party-player/shared';
	import { useI18n } from '../i18n/svelte.svelte';
	import { cn } from '../utils';
	import type { PlaybackViewLike, SkipViewLike } from '../types';
	import Button from './Button.svelte';
	import Progress from './Progress.svelte';

	type Props = {
		playback?: PlaybackViewLike | null;
		skip?: SkipViewLike | null;
		myVote?: SkipVoteChoice | null;
		participantId?: string | null;
		isMember?: boolean;
		eligible?: boolean;
		busy?: boolean;
		showSkipButton?: boolean;
		showKeepButton?: boolean;
		class?: string;
		onSkip?: () => void;
		onVote?: (choice: SkipVoteChoice) => void;
	};

	let {
		playback = null,
		skip = null,
		myVote = null,
		participantId = null,
		isMember = false,
		eligible,
		busy = false,
		showSkipButton = true,
		showKeepButton = true,
		class: className = '',
		onSkip,
		onVote
	}: Props = $props();

	const i18n = useI18n();

	const relevantSkip = $derived.by(() => {
		if (!playback || !skip) return null;
		if (
			typeof playback.playback_id === 'string' &&
			playback.playback_id &&
			typeof skip.playback_id === 'string' &&
			skip.playback_id &&
			playback.playback_id !== skip.playback_id
		) {
			return null;
		}
		return skip;
	});
	const open = $derived(Boolean(relevantSkip?.open));
	const eligibleCount = $derived(Math.max(0, Math.floor(relevantSkip?.eligible_voters ?? 0)));
	const yes = $derived(Math.max(0, Math.floor(relevantSkip?.yes_votes ?? 0)));
	const no = $derived(Math.max(0, Math.floor(relevantSkip?.no_votes ?? 0)));
	const cast = $derived(Math.max(0, Math.floor(relevantSkip?.votes_cast ?? 0)));
	const needed = $derived(eligibleCount > 0 ? Math.floor(eligibleCount / 2) + 1 : 0);
	const percent = $derived(
		eligibleCount > 0 ? Math.min(100, Math.round((yes / eligibleCount) * 100)) : 0
	);
	const eligibleForMe = $derived.by(() => {
		if (eligible !== undefined) return eligible;
		if (!relevantSkip) return true;
		const list = relevantSkip.eligible_participants;
		if (Array.isArray(list) && list.length > 0) {
			return Boolean(participantId && list.includes(participantId));
		}
		return Boolean(isMember);
	});
	const isVoteOpen = $derived(open && relevantSkip?.outcome === 'open');
	const outcome = $derived(relevantSkip?.outcome ?? '');
	const closedMotion = $derived(Boolean(relevantSkip && !open));
	const canVote = $derived(isMember && eligibleForMe);

	const badgeKey = $derived.by(() => {
		if (!playback) return 'skip.noVote';
		if (!relevantSkip) return 'skip.noVote';
		if (open) return 'skip.voteOpen';
		if (outcome === 'passed') return 'skip.passed';
		if (outcome === 'rejected') return 'skip.rejected';
		if (outcome === 'expired') return 'skip.expired';
		return 'skip.closed';
	});
	const badgeTone = $derived.by(() => {
		if (!playback || !relevantSkip) return 'border-white/10 bg-white/[0.05] text-white/60';
		if (open) return 'border-violet-400/30 bg-violet-500/15 text-violet-100';
		if (outcome === 'passed') return 'border-emerald-400/30 bg-emerald-500/15 text-emerald-100';
		if (outcome === 'rejected') return 'border-rose-400/30 bg-rose-500/15 text-rose-100';
		return 'border-white/10 bg-white/[0.05] text-white/60';
	});
	const title = $derived(!playback ? i18n.t('skip.nothingPlaying') : i18n.t('skip.title'));
	const requester = $derived(
		relevantSkip?.requested_by_name?.trim() ||
			relevantSkip?.requested_by?.trim() ||
			i18n.t('skip.requesterUnknown')
	);
	const outcomeText = $derived.by(() => {
		if (!playback) return i18n.t('skip.emptyOutcome');
		if (!relevantSkip) return i18n.t('skip.noVoteOutcome');
		if (open) {
			const hasRequester = Boolean(relevantSkip.requested_by || relevantSkip.requested_by_name);
			return hasRequester
				? i18n.t('skip.openOutcome', { requester, needed, eligible: eligibleCount })
				: i18n.t('skip.openOutcomeAnonymous', { needed, eligible: eligibleCount });
		}
		if (outcome === 'passed') return i18n.t('skip.passedOutcome');
		if (outcome === 'rejected') return i18n.t('skip.rejectedOutcome');
		if (outcome === 'expired') return i18n.t('skip.expiredOutcome');
		return i18n.t('skip.closedOutcome');
	});
	const hint = $derived.by(() => {
		if (!playback) return '';
		if (!isMember) return i18n.t('skip.hintMemberOnly');
		if (open && !eligibleForMe) return i18n.t('skip.hintNotEligible');
		if (open && myVote === 'yes') return i18n.t('skip.hintVotedYes');
		if (open && myVote === 'no') return i18n.t('skip.hintVotedNo');
		if (open) return i18n.t('skip.hintOneVote');
		return '';
	});
	const countsText = $derived(i18n.t('skip.counts', { yes, no, cast, eligible: eligibleCount }));
	const skipDisabled = $derived(
		!playback || !isMember || busy || Boolean(myVote) || closedMotion || !eligibleForMe
	);
	const keepDisabled = $derived(
		!playback || !isVoteOpen || !isMember || busy || Boolean(myVote) || !eligibleForMe
	);
</script>

<div class={cn('panel p-4', className)} role="group" aria-label={title}>
	<div class="flex items-center justify-between gap-2">
		<h3 class="text-sm font-semibold text-white">{title}</h3>
		<span class={cn('rounded-full border px-2.5 py-1 text-[11px] font-semibold', badgeTone)}>
			{i18n.t(badgeKey)}
		</span>
	</div>
	<Progress
		value={percent}
		max={100}
		label={i18n.t('skip.title')}
		tone={outcome === 'rejected' ? 'danger' : outcome === 'passed' ? 'success' : 'accent'}
		class="mt-3"
	/>
	<p class="mt-2 text-xs text-white/55">{countsText}</p>
	<p class="mt-1 text-sm text-white/75">{outcomeText}</p>
	{#if hint}
		<p class="mt-1 text-xs text-white/50">{hint}</p>
	{/if}
	<div class="mt-3 flex flex-wrap items-center gap-2">
		{#if showSkipButton && onSkip}
			<Button
				variant={myVote === 'yes' ? 'success' : 'secondary'}
				size="sm"
				disabled={skipDisabled}
				aria-pressed={myVote === 'yes' ? 'true' : 'false'}
				onclick={() => onSkip?.()}
			>
				{myVote === 'yes' ? i18n.t('a11y.votedSkip') : i18n.t('a11y.skip')}
			</Button>
		{/if}
		{#if showKeepButton && onVote}
			<Button
				variant={myVote === 'no' ? 'success' : 'secondary'}
				size="sm"
				disabled={keepDisabled}
				aria-pressed={myVote === 'no' ? 'true' : 'false'}
				onclick={() => onVote?.('no')}
			>
				{myVote === 'no' ? i18n.t('a11y.votedKeep') : i18n.t('a11y.keep')}
			</Button>
		{/if}
	</div>
</div>
