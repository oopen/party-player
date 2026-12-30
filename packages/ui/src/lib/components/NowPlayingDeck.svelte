<script lang="ts">
	import type { Snippet } from 'svelte';
	import { Heart } from '@lucide/svelte';
	import {
		clamp01,
		formatDuration,
		likeCountText,
		providerLabel,
		type SkipVoteChoice
	} from '@party-player/shared';
	import { useI18n } from '../i18n/svelte.svelte';
	import { cn } from '../utils';
	import type { PlaybackStatusView, PlaybackViewLike, SkipViewLike } from '../types';
	import Badge from './Badge.svelte';
	import NowPlayingBackdrop from './NowPlayingBackdrop.svelte';
	import Progress from './Progress.svelte';
	import QualityBadge from './QualityBadge.svelte';
	import SkipVotePanel from './SkipVotePanel.svelte';
	import TrackArtwork from './TrackArtwork.svelte';
	import TrackStatusBadges from './TrackStatusBadges.svelte';
	import WaveformProgress from './WaveformProgress.svelte';

	type Props = {
		variant?: 'compact' | 'expanded' | 'screen';
		playback?: PlaybackViewLike | null;
		status?: PlaybackStatusView | null;
		position?: number | null;
		duration?: number | null;
		progress?: number;
		peaks?: number[] | null;
		onSeek?: (fraction: number) => void;
		liked?: boolean;
		likeCount?: number | null;
		canLike?: boolean;
		likeBusy?: boolean;
		onLike?: () => void;
		skip?: SkipViewLike | null;
		myVote?: SkipVoteChoice | null;
		participantId?: string | null;
		canVote?: boolean;
		skipEligible?: boolean;
		skipBusy?: boolean;
		showSkipPanel?: boolean;
		onSkip?: () => void;
		onVote?: (choice: SkipVoteChoice) => void;
		onArtistClick?: (artist: string) => void;
		onOpen?: () => void;
		openLabel?: string;
		hostBadge?: string | null;
		class?: string;
		actions?: Snippet;
		footer?: Snippet;
	};

	let {
		variant = 'compact',
		playback = null,
		status = null,
		position = null,
		duration = null,
		progress,
		peaks = null,
		onSeek,
		liked = false,
		likeCount = null,
		canLike = false,
		likeBusy = false,
		onLike,
		skip = null,
		myVote = null,
		participantId = null,
		canVote = false,
		skipEligible,
		skipBusy = false,
		showSkipPanel = false,
		onSkip,
		onVote,
		onArtistClick,
		onOpen,
		openLabel,
		hostBadge = null,
		class: className = '',
		actions,
		footer
	}: Props = $props();

	const i18n = useI18n();

	const current = $derived(playback ?? null);
	const owner = $derived(current?.display_name?.trim() || i18n.t('common.guest'));
	const title = $derived(current?.title?.trim() || i18n.t('common.untitled'));
	const artist = $derived(current?.artist?.trim() || '');
	const provider = $derived(current?.provider?.trim() || '');
	const providerName = $derived(providerLabel(provider));
	const round = $derived(
		typeof current?.round === 'number' && Number.isFinite(current.round) ? current.round : null
	);
	const durationValue = $derived(
		typeof duration === 'number' && duration > 0
			? duration
			: typeof status?.duration_secs === 'number' && status.duration_secs > 0
				? status.duration_secs
				: null
	);
	const positionValue = $derived(
		typeof position === 'number' && Number.isFinite(position)
			? Math.max(0, position)
			: typeof status?.position_secs === 'number' && Number.isFinite(status.position_secs)
				? Math.max(0, status.position_secs)
				: null
	);
	const fraction = $derived.by(() => {
		if (typeof progress === 'number' && Number.isFinite(progress)) return clamp01(progress);
		if (positionValue != null && durationValue != null) {
			return clamp01(positionValue / durationValue);
		}
		return 0;
	});
	const elapsedLabel = $derived(formatDuration(positionValue, { fallback: '0:00' }));
	const durationLabel = $derived(formatDuration(durationValue, { fallback: '—' }));
	const progressValueText = $derived(
		durationValue != null
			? i18n.t('guest.player.elapsedOf', { elapsed: elapsedLabel, duration: durationLabel })
			: elapsedLabel
	);
	const state = $derived.by(() => {
		if (!current) return { key: 'idle', label: i18n.t('guest.player.stateIdle') };
		if (status?.preparing) {
			const percent =
				typeof status.prepare_progress === 'number' && Number.isFinite(status.prepare_progress)
					? Math.round(clamp01(status.prepare_progress) * 100)
					: null;
			return {
				key: 'loading',
				label:
					percent != null
						? i18n.t('guest.player.statePreparingPercent', { percent })
						: i18n.t('guest.player.statePreparing')
			};
		}
		if (status?.playing) {
			return status.paused
				? { key: 'paused', label: i18n.t('guest.player.statePaused') }
				: { key: 'playing', label: i18n.t('guest.player.statePlaying') };
		}
		return { key: 'waiting', label: i18n.t('guest.player.stateWaiting') };
	});
	const stateClass = $derived(
		state.key === 'playing'
			? 'border-emerald-400/30 bg-emerald-500/15 text-emerald-100'
			: state.key === 'loading'
				? 'border-violet-400/30 bg-violet-500/15 text-violet-100'
				: state.key === 'paused'
					? 'border-amber-400/30 bg-amber-500/15 text-amber-100'
					: 'border-white/10 bg-white/[0.05] text-white/60'
	);
	const metaLine = $derived.by(() => {
		if (!current) return '';
		const key = current.auto_filled ? 'guest.player.autoFilledBy' : 'guest.player.proposedBy';
		const base = i18n.t(key, { name: owner });
		return round != null ? `${base} · ${i18n.t('guest.player.roundLabel', { round })}` : base;
	});
	const metaWithProvider = $derived(current ? `${metaLine} · ${providerName}` : '');
	const relevantSkip = $derived.by(() => {
		if (!current || !skip) return null;
		if (current.playback_id && skip.playback_id && current.playback_id !== skip.playback_id) {
			return null;
		}
		return skip;
	});
	const skipOpen = $derived(Boolean(relevantSkip?.open));
	const skipNeeded = $derived(Math.max(0, Math.floor(relevantSkip?.eligible_voters ?? 0) / 2) + 1);
	const skipLabel = $derived.by(() => {
		if (myVote === 'yes') return i18n.t('a11y.votedSkip');
		if (myVote === 'no') return i18n.t('a11y.votedKeep');
		if (skipBusy) return '…';
		if (skipEligible === false) return i18n.t('skip.notEligibleLabel');
		if (relevantSkip && !skipOpen) return i18n.t('a11y.voteClosed');
		return i18n.t('a11y.skip');
	});
	const skipDisabled = $derived(
		!current ||
			!canVote ||
			skipBusy ||
			Boolean(myVote) ||
			(relevantSkip ? !skipOpen : false) ||
			skipEligible === false
	);
	const skipTitle = $derived(
		skipOpen && relevantSkip
			? i18n.t('a11y.skipOpenWithVotes', {
					yes: relevantSkip.yes_votes ?? 0,
					needed: skipNeeded
				})
			: i18n.t('a11y.skipOpen')
	);
	const skipStatusText = $derived.by(() => {
		if (!relevantSkip) return i18n.t('skip.noVote');
		if (relevantSkip.open) return i18n.t('skip.voteOpen');
		if (relevantSkip.outcome === 'passed') return i18n.t('skip.passed');
		if (relevantSkip.outcome === 'rejected') return i18n.t('skip.rejected');
		if (relevantSkip.outcome === 'expired') return i18n.t('skip.expired');
		return i18n.t('skip.closed');
	});
	const likeLabel = $derived(
		likeBusy
			? i18n.t('likes.likeBusy')
			: liked
				? i18n.t('likes.unlikeTrack')
				: i18n.t('likes.likeTrack')
	);
	const likeActionLabel = $derived(
		likeBusy ? i18n.t('likes.likeBusy') : liked ? i18n.t('likes.liked') : i18n.t('likes.like')
	);
	const likeCountValue = $derived(
		typeof likeCount === 'number' && Number.isFinite(likeCount)
			? Math.max(0, Math.floor(likeCount))
			: Math.max(0, Math.floor(current?.like_count ?? 0))
	);
	const likeCountLabel = $derived(likeCountText(likeCountValue));
	const resolvedOpenLabel = $derived(openLabel ?? i18n.t('guest.player.openSheet'));

	function handleLike(event: MouseEvent) {
		event.stopPropagation();
		if (!likeBusy) onLike?.();
	}

	function handleSkip(event: MouseEvent) {
		event.stopPropagation();
		if (!skipDisabled) onSkip?.();
	}
</script>

{#if !current}
	<section
		class={cn(
			'relative overflow-hidden rounded-3xl border border-white/10 bg-white/[0.03] text-center',
			variant === 'compact' ? 'px-4 py-3' : 'px-6 py-10',
			className
		)}
		aria-label={i18n.t('guest.player.nowPlaying')}
	>
		<p class={variant === 'compact' ? 'text-sm text-white/60' : 'text-lg font-semibold text-white'}>
			{i18n.t('guest.player.nothingPlaying')}
		</p>
		{#if variant !== 'compact'}
			<p class="mt-1 text-sm text-white/45">{i18n.t('guest.player.queuePrompt')}</p>
		{/if}
	</section>
{:else if variant === 'compact'}
	<section
		class={cn(
			'relative overflow-hidden rounded-3xl border border-white/10 bg-ink-900/90 shadow-panel',
			className
		)}
		aria-label={i18n.t('guest.player.nowPlaying')}
	>
		<div class="flex items-center gap-1 p-1.5">
			<button
				type="button"
				class="flex min-w-0 flex-1 items-center gap-3 rounded-2xl p-1 text-left focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
				onclick={() => onOpen?.()}
				aria-haspopup={onOpen ? 'dialog' : undefined}
				aria-label={resolvedOpenLabel}
			>
				<TrackArtwork
					{provider}
					sourceId={current.source_id}
					{title}
					variant="sm"
					class="h-12 w-12 rounded-xl"
				/>
				<span class="min-w-0 flex-1">
					<span class="block truncate text-sm font-semibold text-white">{title}</span>
					<span class="block truncate text-xs text-white/55">{metaLine}</span>
					<span class="mt-1.5 block">
						<Progress
							value={fraction * 100}
							max={100}
							label={i18n.t('guest.player.waveformLabel')}
							valueText={progressValueText}
							class="h-1"
						/>
					</span>
				</span>
			</button>
			{#if onLike}
				<button
					type="button"
					class="inline-flex h-11 min-w-11 shrink-0 items-center justify-center gap-1 rounded-full px-2 text-xs font-semibold text-white/70 transition hover:bg-white/[0.07] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-40 motion-reduce:transition-none"
					aria-pressed={liked ? 'true' : 'false'}
					aria-label={likeLabel}
					disabled={!canLike || likeBusy}
					onclick={handleLike}
				>
					<Heart
						class={cn('h-5 w-5', liked && 'fill-current text-fuchsia-300')}
						aria-hidden="true"
					/>
					<span>{likeCountValue}</span>
				</button>
			{/if}
			{#if onSkip}
				<button
					type="button"
					class="inline-flex h-11 shrink-0 items-center justify-center rounded-full border border-white/10 bg-white/[0.05] px-3 text-xs font-semibold text-white/80 transition hover:bg-white/[0.09] focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-40 motion-reduce:transition-none"
					aria-label={skipLabel}
					title={skipTitle}
					disabled={skipDisabled}
					onclick={handleSkip}
				>
					{skipLabel}
				</button>
			{/if}
			{@render actions?.()}
		</div>
	</section>
{:else if variant === 'expanded'}
	<section
		class={cn(
			'relative overflow-hidden rounded-3xl border border-white/10 bg-ink-900 p-5 shadow-panel',
			className
		)}
		aria-label={i18n.t('guest.player.nowPlaying')}
	>
		<NowPlayingBackdrop {provider} sourceId={current.source_id} {title} />
		<div class="relative flex flex-col gap-4">
			<div
				class="flex flex-col items-center gap-4 text-center sm:flex-row sm:items-start sm:text-left"
			>
				<TrackArtwork
					{provider}
					sourceId={current.source_id}
					{title}
					variant="xl"
					class="h-36 w-36 rounded-3xl sm:h-40 sm:w-40"
				/>
				<div class="min-w-0 flex-1">
					<div class="flex flex-wrap items-center justify-center gap-1.5 sm:justify-start">
						<span
							class={cn('rounded-full border px-2.5 py-1 text-[11px] font-semibold', stateClass)}
						>
							{state.label}
						</span>
						<Badge tone="sky">{providerName}</Badge>
						{#if round != null}
							<Badge tone="neutral">{i18n.t('guest.player.roundLabel', { round })}</Badge>
						{/if}
						<TrackStatusBadges cached={Boolean(current.cached)} origin={current.origin} />
						{#if current.quality}
							<QualityBadge quality={current.quality} compact />
						{/if}
						{#if current.auto_filled}
							<Badge tone="accent">{i18n.t('queue.autoFilledBadge')}</Badge>
						{/if}
						{#if hostBadge}
							<Badge tone="amber">{hostBadge}</Badge>
						{/if}
					</div>
					<h2 class="mt-2 truncate text-xl font-bold tracking-tight text-white sm:text-2xl">
						{title}
					</h2>
					{#if artist}
						{#if onArtistClick}
							<button
								type="button"
								class="mt-1 truncate text-sm font-medium text-fuchsia-200 underline-offset-2 hover:underline focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
								onclick={() => onArtistClick(artist)}
							>
								{artist}
							</button>
						{:else}
							<p class="mt-1 truncate text-sm text-white/70">{artist}</p>
						{/if}
					{/if}
					<p class="mt-1 text-xs text-white/50">{metaWithProvider}</p>
				</div>
			</div>
			<div>
				{#if peaks && peaks.length > 0}
					<WaveformProgress
						{peaks}
						progress={fraction}
						label={i18n.t('guest.player.waveformLabel')}
						valueText={progressValueText}
						{onSeek}
						interactive={Boolean(onSeek)}
					/>
				{:else}
					<Progress
						value={fraction * 100}
						max={100}
						label={i18n.t('guest.player.waveformLabel')}
						valueText={progressValueText}
					/>
				{/if}
				<div class="mt-1 flex items-center justify-between text-[11px] text-white/50 tabular-nums">
					<span>{elapsedLabel}</span>
					<span>{durationLabel}</span>
				</div>
			</div>
			<div class="flex flex-wrap items-center justify-between gap-3">
				{#if onLike}
					<button
						type="button"
						class={cn(
							'inline-flex min-h-11 items-center gap-2 rounded-full border px-3.5 text-sm font-semibold transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-40 motion-reduce:transition-none',
							liked
								? 'border-fuchsia-400/40 bg-fuchsia-500/20 text-fuchsia-50'
								: 'border-white/10 bg-white/[0.05] text-white/80 hover:bg-white/[0.09]'
						)}
						aria-pressed={liked ? 'true' : 'false'}
						aria-label={likeLabel}
						disabled={!canLike || likeBusy}
						onclick={() => {
							if (!likeBusy) onLike?.();
						}}
					>
						<Heart class={cn('h-4 w-4', liked && 'fill-current')} aria-hidden="true" />
						<span>{likeActionLabel}</span>
						<span class="text-white/55 tabular-nums">{likeCountValue}</span>
					</button>
				{:else}
					<span
						class="inline-flex items-center gap-1.5 text-sm text-white/65"
						aria-label={likeCountLabel}
					>
						<Heart class="h-4 w-4" aria-hidden="true" />
						<span>{likeCountValue}</span>
					</span>
				{/if}
				{@render actions?.()}
			</div>
			{#if showSkipPanel || onSkip || onVote}
				<SkipVotePanel
					playback={current}
					{skip}
					{myVote}
					{participantId}
					isMember={canVote}
					eligible={skipEligible}
					busy={skipBusy}
					{onSkip}
					{onVote}
				/>
			{/if}
			{@render footer?.()}
		</div>
	</section>
{:else}
	<section
		class={cn(
			'relative overflow-hidden rounded-3xl border border-white/10 bg-ink-900 p-6 shadow-panel',
			className
		)}
		aria-label={i18n.t('screen.hero.readOnlyAria')}
	>
		<NowPlayingBackdrop {provider} sourceId={current.source_id} {title} />
		<div class="relative flex flex-col gap-5">
			<div
				class="flex flex-col items-center gap-6 text-center lg:flex-row lg:items-start lg:text-left"
			>
				<TrackArtwork
					{provider}
					sourceId={current.source_id}
					{title}
					variant="xl"
					class="h-48 w-48 rounded-[2rem] lg:h-56 lg:w-56"
				/>
				<div class="min-w-0 flex-1">
					<div class="flex flex-wrap items-center justify-center gap-2 lg:justify-start">
						<span class={cn('rounded-full border px-3 py-1 text-xs font-semibold', stateClass)}>
							{state.label}
						</span>
						<Badge tone="sky">{providerName}</Badge>
						{#if round != null}
							<Badge tone="neutral">{i18n.t('guest.player.roundLabel', { round })}</Badge>
						{/if}
						<TrackStatusBadges cached={Boolean(current.cached)} origin={current.origin} />
						{#if current.quality}
							<QualityBadge quality={current.quality} compact />
						{/if}
						{#if current.auto_filled}
							<Badge tone="accent">{i18n.t('queue.autoFilledBadge')}</Badge>
						{/if}
						{#if hostBadge}
							<Badge tone="amber">{hostBadge}</Badge>
						{/if}
					</div>
					<h1 class="mt-3 line-clamp-2 text-3xl font-black tracking-tight text-white lg:text-5xl">
						{title}
					</h1>
					{#if artist}
						{#if onArtistClick}
							<button
								type="button"
								class="mt-2 text-lg font-semibold text-fuchsia-200 underline-offset-4 hover:underline focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none lg:text-2xl"
								onclick={() => onArtistClick(artist)}
							>
								{artist}
							</button>
						{:else}
							<p class="mt-2 text-lg text-white/75 lg:text-2xl">{artist}</p>
						{/if}
					{/if}
					<p class="mt-2 text-sm text-white/55 lg:text-base">{metaWithProvider}</p>
				</div>
			</div>
			<div>
				{#if peaks && peaks.length > 0}
					<WaveformProgress
						{peaks}
						progress={fraction}
						label={i18n.t('guest.player.waveformLabel')}
						valueText={progressValueText}
						maxBars={160}
					/>
				{:else}
					<Progress
						value={fraction * 100}
						max={100}
						label={i18n.t('guest.player.waveformLabel')}
						valueText={progressValueText}
					/>
				{/if}
				<div class="mt-1 flex items-center justify-between text-xs text-white/55 tabular-nums">
					<span>{elapsedLabel}</span>
					<span>{durationLabel}</span>
				</div>
			</div>
			<div class="flex flex-wrap items-center justify-between gap-3 text-sm text-white/70">
				<span class="inline-flex items-center gap-2" aria-label={likeCountLabel}>
					<Heart class="h-5 w-5" aria-hidden="true" />
					<span>{likeCountValue}</span>
				</span>
				<span
					class="inline-flex items-center gap-2 rounded-full border border-white/10 bg-white/[0.05] px-3 py-1.5 text-xs font-semibold text-white/75"
				>
					{i18n.t('guest.player.skipNotice')}: {skipStatusText}
				</span>
				{@render actions?.()}
			</div>
			{@render footer?.()}
		</div>
	</section>
{/if}
