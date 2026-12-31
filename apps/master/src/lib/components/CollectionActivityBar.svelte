<script lang="ts">
	import { LoaderCircle, Pause, Play, Square } from '@lucide/svelte';
	import { t } from '../i18n';
	import type { CollectionActivityState } from '../library';

	interface Props {
		activity: CollectionActivityState;
		class?: string;
		onopen?: () => void;
		onpause?: () => void;
		onresume?: () => void;
		onstop?: () => void;
		onstopbackground?: () => void;
		tagReadingPaused?: boolean;
		tagReadingStopped?: boolean;
		tagReadingBusy?: boolean;
		backgroundBusy?: boolean;
	}

	let {
		activity,
		class: className = '',
		onopen,
		onpause,
		onresume,
		onstop,
		onstopbackground,
		tagReadingPaused = false,
		tagReadingStopped = false,
		tagReadingBusy = false,
		backgroundBusy = false
	}: Props = $props();

	const visible = $derived(!activity.idle && activity.phase !== 'idle');
	const scanning = $derived(activity.phase === 'scanning');
	const metadata = $derived(activity.phase === 'metadata');
	const metadataPercent = $derived(
		activity.metadataTotalCount > 0
			? Math.min(
					100,
					Math.max(
						0,
						Math.round((activity.metadataProbedCount / activity.metadataTotalCount) * 100)
					)
				)
			: 0
	);
	const indeterminate = $derived(
		scanning
			? activity.scanProgress == null
			: metadata
				? activity.metadataTotalCount <= 0
				: activity.analysisProgress == null
	);
	const progressValue = $derived(
		scanning
			? (activity.scanProgress ?? 0)
			: metadata
				? metadataPercent
				: (activity.analysisProgress ?? 0)
	);
	const progressLabel = $derived(
		scanning
			? t('collection.activity.scanProgressLabel')
			: metadata
				? t('collection.activity.metadataLabel')
				: t('collection.activity.analysisProgressLabel')
	);

	const primaryText = $derived.by(() => {
		if (scanning) {
			const count = activity.scanningFolderCount;
			const percent = activity.scanProgress;
			if (count > 0) {
				if (percent != null) {
					return count === 1
						? t('collection.activity.scanningPercentOne', { percent })
						: t('collection.activity.scanningPercent', { count, percent });
				}
				return count === 1
					? t('collection.activity.scanningOne')
					: t('collection.activity.scanning', { count });
			}
			return activity.queuedFolderCount === 1
				? t('collection.activity.queuedFoldersOne')
				: t('collection.activity.queuedFolders', { count: activity.queuedFolderCount });
		}
		if (metadata) {
			if (activity.metadataTotalCount > 0) {
				return t('collection.activity.metadataProgress', {
					probed: activity.metadataProbedCount,
					total: activity.metadataTotalCount
				});
			}
			return t('collection.activity.metadataPending');
		}
		if (activity.analyzingCount > 0) {
			return activity.analyzingCount === 1
				? t('collection.activity.analyzingOne')
				: t('collection.activity.analyzing', { count: activity.analyzingCount });
		}
		return activity.pendingCount === 1
			? t('collection.activity.analysisQueuedOne')
			: t('collection.activity.analysisQueued', { count: activity.pendingCount });
	});

	const detailText = $derived.by(() => {
		if (scanning) {
			if (activity.scanningFolderCount > 0 && activity.queuedFolderCount > 0) {
				return activity.queuedFolderCount === 1
					? t('collection.activity.queuedFoldersOne')
					: t('collection.activity.queuedFolders', { count: activity.queuedFolderCount });
			}
			return null;
		}
		if (metadata) return null;
		if (activity.analyzingCount > 0 && activity.pendingCount > 0) {
			return activity.pendingCount === 1
				? t('collection.activity.analysisQueuedOne')
				: t('collection.activity.analysisQueued', { count: activity.pendingCount });
		}
		return null;
	});

	const folderNamesText = $derived.by(() => {
		const parts: string[] = [];
		if (activity.scanningFolders.length > 0) {
			parts.push(
				t('collection.activity.scanningNames', { names: activity.scanningFolders.join(', ') })
			);
		}
		if (activity.queuedFolders.length > 0) {
			parts.push(
				t('collection.activity.queuedNames', { names: activity.queuedFolders.join(', ') })
			);
		}
		return parts.join(' · ');
	});

	const pausedVisual = $derived(activity.paused || tagReadingPaused || tagReadingStopped);

	const pausedText = $derived.by(() => {
		if (metadata && tagReadingStopped) {
			return t('collection.activity.stoppedTagReading');
		}
		if (metadata && tagReadingPaused) {
			return t('collection.activity.pausedTagReading');
		}
		if (!activity.paused) return null;
		if (activity.pauseSource === 'power') {
			const reason = activity.pauseReason?.trim();
			return reason
				? t('collection.activity.pausedPower', { reason })
				: t('collection.activity.pausedPowerDefault');
		}
		if (activity.pauseSource === 'playback') {
			return t('collection.activity.pausedPlayback');
		}
		return t('collection.activity.pausedLabel');
	});

	const showMetadataControls = $derived(metadata && Boolean(onpause || onresume || onstop));
	const showBackgroundStop = $derived(
		activity.phase === 'analyzing' && activity.pendingCount > 0 && Boolean(onstopbackground)
	);
</script>

{#if visible}
	<section
		role="status"
		aria-live="polite"
		aria-label={t('collection.activity.regionLabel')}
		data-collection-activity
		class="relative z-20 shrink-0 border-b border-fuchsia-400/15 bg-[linear-gradient(100deg,rgba(139,92,246,0.14),rgba(217,70,239,0.1)_55%,rgba(251,146,60,0.08))] px-3 py-2 lg:px-4 {className}"
	>
		<div class="mx-auto flex w-full max-w-[1600px] items-center gap-2 text-[11px] sm:text-xs">
			<button
				type="button"
				class="group -mx-1 flex min-w-0 flex-1 flex-wrap items-center gap-x-3 gap-y-1.5 rounded-xl px-1 py-0.5 text-left transition hover:bg-white/[0.05] focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
				onclick={() => onopen?.()}
				aria-label={t('collection.activity.openFolders')}
				title={t('collection.activity.openFoldersTitle')}
			>
				<span class="inline-flex min-w-0 shrink-0 items-center gap-2 font-semibold text-white">
					{#if pausedVisual}
						<Pause class="h-3.5 w-3.5 shrink-0 text-amber-200" aria-hidden="true" />
					{:else}
						<LoaderCircle
							class="h-3.5 w-3.5 shrink-0 animate-spin text-fuchsia-200"
							aria-hidden="true"
						/>
					{/if}
					<span class="truncate">{primaryText}</span>
				</span>

				<span
					class="relative block h-1.5 min-w-[120px] flex-1 overflow-hidden rounded-full bg-white/[0.08]"
					role="progressbar"
					aria-label={progressLabel}
					aria-valuemin="0"
					aria-valuemax="100"
					aria-valuenow={indeterminate ? undefined : progressValue}
					aria-valuetext={indeterminate ? t('collection.activity.indeterminate') : undefined}
				>
					{#if indeterminate}
						<span class="progress-indeterminate block h-full"></span>
					{:else}
						<span
							class="bg-accent-gradient block h-full rounded-full transition-[width] duration-500"
							style="width: {progressValue}%"
						></span>
					{/if}
				</span>

				{#if detailText}
					<span class="min-w-0 truncate font-mono text-[11px] text-white/55 tabular-nums">
						{detailText}
					</span>
				{/if}

				{#if pausedText}
					<span
						class="inline-flex shrink-0 items-center gap-1 rounded-full border border-amber-300/25 bg-amber-400/10 px-2 py-0.5 text-[10px] font-semibold text-amber-100"
					>
						<Pause class="h-2.5 w-2.5" aria-hidden="true" />
						{pausedText}
					</span>
				{/if}
			</button>

			{#if showMetadataControls || showBackgroundStop}
				<div class="flex shrink-0 items-center gap-1.5">
					{#if showMetadataControls}
						{#if tagReadingStopped || tagReadingPaused}
							<button
								type="button"
								class="inline-flex h-7 items-center gap-1 rounded-full border border-white/12 bg-white/[0.06] px-2 text-[10px] font-semibold text-white/80 transition hover:bg-white/[0.12] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-50"
								onclick={() => onresume?.()}
								disabled={tagReadingBusy}
								title={t('collection.activity.resumeTagReading')}
								aria-label={t('collection.activity.resumeTagReading')}
							>
								<Play class="h-3 w-3" aria-hidden="true" />
								{t('collection.activity.resume')}
							</button>
						{:else if onpause}
							<button
								type="button"
								class="inline-flex h-7 items-center gap-1 rounded-full border border-white/12 bg-white/[0.06] px-2 text-[10px] font-semibold text-white/80 transition hover:bg-white/[0.12] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-50"
								onclick={() => onpause?.()}
								disabled={tagReadingBusy}
								title={t('collection.activity.pauseTagReading')}
								aria-label={t('collection.activity.pauseTagReading')}
							>
								<Pause class="h-3 w-3" aria-hidden="true" />
								{t('collection.activity.pause')}
							</button>
						{/if}
						{#if !tagReadingStopped && onstop}
							<button
								type="button"
								class="inline-flex h-7 items-center gap-1 rounded-full border border-rose-300/25 bg-rose-500/10 px-2 text-[10px] font-semibold text-rose-100 transition hover:bg-rose-500/20 focus-visible:ring-2 focus-visible:ring-rose-300 focus-visible:outline-none disabled:opacity-50"
								onclick={() => onstop?.()}
								disabled={tagReadingBusy}
								title={t('collection.activity.stopTagReading')}
								aria-label={t('collection.activity.stopTagReading')}
							>
								<Square class="h-3 w-3 fill-current" aria-hidden="true" />
								{t('collection.activity.stop')}
							</button>
						{/if}
					{/if}
					{#if showBackgroundStop}
						<button
							type="button"
							class="inline-flex h-7 items-center gap-1 rounded-full border border-rose-300/25 bg-rose-500/10 px-2 text-[10px] font-semibold text-rose-100 transition hover:bg-rose-500/20 focus-visible:ring-2 focus-visible:ring-rose-300 focus-visible:outline-none disabled:opacity-50"
							onclick={() => onstopbackground?.()}
							disabled={backgroundBusy}
							title={t('collection.activity.stopBackground')}
							aria-label={t('collection.activity.stopBackground')}
						>
							<Square class="h-3 w-3 fill-current" aria-hidden="true" />
							{t('collection.activity.stop')}
						</button>
					{/if}
				</div>
			{/if}
		</div>

		{#if folderNamesText}
			<p
				class="mx-auto mt-1 w-full max-w-[1600px] truncate text-[10.5px] text-white/40"
				title={folderNamesText}
			>
				{folderNamesText}
			</p>
		{/if}
	</section>
{/if}
