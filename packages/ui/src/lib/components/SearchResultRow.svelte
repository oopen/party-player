<script lang="ts">
	import type { Snippet } from 'svelte';
	import {
		formatDuration,
		providerLabel,
		type QualityInfoLike,
		type SearchResultLike
	} from '@party-player/shared';
	import { useI18n } from '../i18n/svelte.svelte';
	import { cn } from '../utils';
	import type { SearchQueueState } from '../types';
	import Button from './Button.svelte';
	import QualityBadge from './QualityBadge.svelte';
	import TrackArtwork from './TrackArtwork.svelte';
	import TrackStatusBadges from './TrackStatusBadges.svelte';

	type Props = {
		item: SearchResultLike;
		index?: number;
		queueState?: SearchQueueState;
		queueDisabled?: boolean;
		quality?: QualityInfoLike | null;
		qualityLabel?: string;
		qualityLoading?: boolean;
		readOnly?: boolean;
		onAdd?: (item: SearchResultLike) => void;
		onArtistClick?: (artist: string) => void;
		rowActions?: Snippet<[SearchResultLike]>;
		remove?: Snippet<[SearchResultLike]>;
		class?: string;
	};

	let {
		item,
		index,
		queueState = 'idle',
		queueDisabled = false,
		quality = null,
		qualityLabel = '',
		qualityLoading = false,
		readOnly = false,
		onAdd,
		onArtistClick,
		rowActions,
		remove,
		class: className = ''
	}: Props = $props();

	const i18n = useI18n();
	const title = $derived(item.title?.trim() || i18n.t('common.untitled'));
	const artist = $derived((item.artist ?? item.author ?? '').trim());
	const duration = $derived(formatDuration(item.duration_secs, { fallback: '' }));
	const provider = $derived(providerLabel(item.provider));
	const isLocal = $derived(
		queueState === 'local' ||
			Boolean(item.local) ||
			item.provider === 'local' ||
			item.origin === 'folder'
	);
	const resolvedQueueState = $derived(queueState === 'idle' && isLocal ? 'local' : queueState);
	const resolvedQuality = $derived(quality ?? item.quality ?? null);
	const fallbackQualityLabel = $derived((qualityLabel ?? '').trim());
	const disabled = $derived(
		queueDisabled || resolvedQueueState !== 'idle' || !onAdd || item.provider === 'local'
	);
	const label = $derived.by(() => {
		if (resolvedQueueState === 'submitting') return i18n.t('queue.adding');
		if (resolvedQueueState === 'queued') return i18n.t('queue.queued');
		if (resolvedQueueState === 'playing') return i18n.t('queue.playing');
		if (resolvedQueueState === 'local') return i18n.t('queue.localOnly');
		if (resolvedQueueState === 'unavailable') return i18n.t('queue.unavailable');
		return i18n.t('queue.queue');
	});
	const ariaLabel = $derived.by(() => {
		if (resolvedQueueState === 'submitting') return i18n.t('queue.addingAria', { title });
		if (resolvedQueueState === 'queued') return i18n.t('queue.queuedAria', { title });
		if (resolvedQueueState === 'playing') return i18n.t('queue.playingAria', { title });
		if (resolvedQueueState === 'local') return i18n.t('queue.localOnly');
		if (resolvedQueueState === 'unavailable') return i18n.t('queue.unavailable');
		return i18n.t('queue.addAria', { title });
	});
	const buttonTitle = $derived.by(() => {
		if (resolvedQueueState === 'local') return i18n.t('errors.localOnlyTitle');
		if (resolvedQueueState === 'unavailable') return i18n.t('errors.unavailableTitle');
		if (resolvedQueueState === 'queued') return i18n.t('queue.alreadyQueued');
		if (resolvedQueueState === 'playing') return i18n.t('queue.alreadyPlaying');
		return ariaLabel;
	});
</script>

<div
	class={cn(
		'flex items-center gap-3 rounded-2xl border border-white/[0.07] bg-white/[0.03] px-2.5 py-2',
		className
	)}
	data-provider={item.provider}
	data-merge-key={item.merge_key ?? ''}
>
	{#if typeof index === 'number'}
		<span
			class="hidden w-6 shrink-0 text-center text-[11px] font-semibold text-white/35 tabular-nums sm:block"
		>
			{index + 1}
		</span>
	{/if}
	<TrackArtwork
		provider={item.provider}
		sourceId={item.source_id}
		{title}
		variant="sm"
		class="h-12 w-12 rounded-xl"
	/>
	<div class="min-w-0 flex-1">
		<p class="truncate text-sm font-semibold text-white">{title}</p>
		<p class="mt-0.5 flex flex-wrap items-center gap-1 truncate text-[11px] text-white/50">
			<span>{provider}</span>
			{#if artist}
				<span>·</span>
				{#if onArtistClick && !readOnly}
					<button
						type="button"
						class="truncate text-fuchsia-200 underline-offset-2 hover:underline focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
						aria-label={i18n.t('discovery.openArtistAria', { artist })}
						onclick={() => onArtistClick(artist)}
					>
						{artist}
					</button>
				{:else}
					<span class="truncate">{artist}</span>
				{/if}
			{/if}
			{#if duration}
				<span>· {duration}</span>
			{/if}
		</p>
		{#if item.album}
			<p class="mt-0.5 truncate text-[11px] text-white/40">
				{i18n.t('discovery.albumTrackMeta', { album: item.album })}
			</p>
		{/if}
		<div class="mt-1 flex flex-wrap items-center gap-1.5">
			<TrackStatusBadges cached={Boolean(item.cached)} local={isLocal} origin={item.origin} />
			{#if resolvedQuality || fallbackQualityLabel || qualityLoading}
				<QualityBadge
					quality={resolvedQuality}
					label={fallbackQualityLabel}
					loading={qualityLoading}
					compact
				/>
			{/if}
		</div>
	</div>
	{#if !readOnly && (rowActions || remove)}
		<div class="flex shrink-0 items-center gap-1">
			{#if rowActions}
				{@render rowActions(item)}
			{/if}
			{#if remove}
				{@render remove(item)}
			{/if}
		</div>
	{/if}
	{#if !readOnly}
		<Button
			variant={resolvedQueueState === 'queued' || resolvedQueueState === 'playing'
				? 'success'
				: 'secondary'}
			size="sm"
			{disabled}
			loading={resolvedQueueState === 'submitting'}
			aria-label={ariaLabel}
			title={buttonTitle}
			class="shrink-0"
			onclick={() => onAdd?.(item)}
		>
			{label}
		</Button>
	{/if}
</div>
