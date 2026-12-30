<script lang="ts">
	import type { Snippet } from 'svelte';
	import {
		groupQueueByRound,
		isUpNextProposal,
		proposalKey,
		providerLabel,
		type ProposalLike
	} from '@party-player/shared';
	import { useI18n } from '../i18n/svelte.svelte';
	import { cn } from '../utils';
	import Badge from './Badge.svelte';
	import EmptyState from './EmptyState.svelte';
	import QualityBadge from './QualityBadge.svelte';
	import TrackArtwork from './TrackArtwork.svelte';
	import TrackStatusBadges from './TrackStatusBadges.svelte';

	type Props = {
		proposals: ProposalLike[];
		currentRound?: number | null;
		myParticipantId?: string | null;
		hostLabel?: string;
		emptyTitle?: string;
		emptyDescription?: string;
		limit?: number;
		showEmpty?: boolean;
		class?: string;
		onArtistClick?: (artist: string) => void;
		actions?: Snippet<[ProposalLike]>;
	};

	let {
		proposals,
		currentRound = null,
		myParticipantId = null,
		hostLabel,
		emptyTitle,
		emptyDescription,
		limit,
		showEmpty = true,
		class: className = '',
		onArtistClick,
		actions
	}: Props = $props();

	const i18n = useI18n();
	const visible = $derived(
		typeof limit === 'number' && limit >= 0 ? proposals.slice(0, limit) : proposals
	);
	const groups = $derived(groupQueueByRound(visible, currentRound));
	const resolvedEmptyTitle = $derived(emptyTitle ?? i18n.t('queue.emptyTitle'));
	const resolvedEmptyDescription = $derived(emptyDescription ?? i18n.t('queue.emptyDetail'));

	function roundLabel(round: number, count: number): string {
		return count === 1
			? i18n.t('queue.roundAriaOne', { round })
			: i18n.t('queue.roundAria', { round, count });
	}
</script>

<div class={cn('min-w-0', className)}>
	{#if proposals.length === 0}
		{#if showEmpty}
			<EmptyState title={resolvedEmptyTitle} description={resolvedEmptyDescription} />
		{/if}
	{:else}
		<ol aria-label={i18n.t('guest.queue.listLabel')} class="flex flex-col gap-2">
			{#each groups as group (group.round)}
				<li
					role="separator"
					aria-label={roundLabel(group.round, group.count)}
					class="flex items-center gap-2 pt-1 text-[11px] font-semibold tracking-[0.14em] text-white/45 uppercase"
				>
					<span class="h-px flex-1 bg-white/10"></span>
					<span class={cn(group.isCurrent && 'text-fuchsia-200')}>
						{group.isCurrent
							? i18n.t('queue.roundCurrent', { round: group.round })
							: i18n.t('queue.round', { round: group.round })}
					</span>
					<span class="rounded-full bg-white/[0.06] px-1.5 py-0.5 text-[10px] text-white/60">
						{group.count}
					</span>
					<span class="h-px flex-1 bg-white/10"></span>
				</li>
				{#each group.items as proposal, itemIndex (proposalKey(proposal, itemIndex))}
					{@const isMine = Boolean(myParticipantId && proposal.participant === myParticipantId)}
					{@const upNext = isUpNextProposal(proposal, visible)}
					{@const artist = proposal.artist?.trim() ?? ''}
					{@const tags = Array.isArray(proposal.style_tags) ? proposal.style_tags.slice(0, 2) : []}
					<li
						class={cn(
							'flex items-center gap-3 rounded-2xl border px-2.5 py-2',
							upNext
								? 'border-fuchsia-400/25 bg-fuchsia-500/[0.07]'
								: 'border-white/[0.06] bg-white/[0.025]',
							isMine && 'ring-1 ring-fuchsia-400/20 ring-inset'
						)}
					>
						<span
							class="w-6 shrink-0 text-center text-[11px] font-semibold text-white/35 tabular-nums"
						>
							{String(itemIndex + 1).padStart(2, '0')}
						</span>
						<TrackArtwork
							provider={proposal.provider}
							sourceId={proposal.source_id}
							title={proposal.title}
							variant="sm"
							class="h-10 w-10 rounded-xl"
						/>
						<div class="min-w-0 flex-1">
							<div class="flex flex-wrap items-center gap-1.5">
								<span class="truncate text-sm font-semibold text-white">
									{proposal.title?.trim() || i18n.t('common.untitled')}
								</span>
								{#if upNext}
									<Badge tone="accent">{i18n.t('queue.upNext')}</Badge>
								{/if}
								{#if isMine}
									<Badge tone="violet">{i18n.t('common.you')}</Badge>
								{/if}
								{#if hostLabel && proposal.participant === 'host'}
									<Badge tone="amber">{hostLabel}</Badge>
								{/if}
							</div>
							<div class="mt-0.5 flex flex-wrap items-center gap-1 text-[11px] text-white/50">
								<span>
									{i18n.t('queue.proposedBy', {
										name: proposal.display_name?.trim() || i18n.t('common.guest')
									})}
								</span>
								{#if proposal.provider}
									<span>· {providerLabel(proposal.provider)}</span>
								{/if}
								{#if artist}
									<span>·</span>
									{#if onArtistClick}
										<button
											type="button"
											class="text-fuchsia-200 underline-offset-2 hover:underline focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
											onclick={() => onArtistClick(artist)}
										>
											{artist}
										</button>
									{:else}
										<span>{artist}</span>
									{/if}
								{/if}
							</div>
							<div class="mt-1 flex flex-wrap items-center gap-1">
								<TrackStatusBadges cached={Boolean(proposal.cached)} origin={proposal.origin} />
								{#if proposal.quality}
									<QualityBadge quality={proposal.quality} compact />
								{/if}
								{#if typeof proposal.bpm === 'number' && Number.isFinite(proposal.bpm) && proposal.bpm > 0}
									<Badge tone="neutral">{Math.round(proposal.bpm)} BPM</Badge>
								{/if}
								{#each tags as tag (String(tag))}
									{#if String(tag).trim()}
										<Badge tone="neutral">{String(tag).replaceAll('_', ' ')}</Badge>
									{/if}
								{/each}
								{#if actions}
									{@render actions(proposal)}
								{/if}
							</div>
						</div>
					</li>
				{/each}
			{/each}
		</ol>
	{/if}
</div>
