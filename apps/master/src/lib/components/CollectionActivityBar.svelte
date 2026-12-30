<script lang="ts">
	import { LoaderCircle, Pause } from '@lucide/svelte';
	import { t } from '../i18n';
	import type { CollectionActivityState } from '../library';

	interface Props {
		activity: CollectionActivityState;
		class?: string;
	}

	let { activity, class: className = '' }: Props = $props();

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
		scanning ? activity.scanProgress == null : metadata ? activity.metadataTotalCount <= 0 : false
	);
	const progressValue = $derived(
		scanning ? (activity.scanProgress ?? 0) : metadata ? metadataPercent : activity.analysisPercent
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
		const parts = [
			t('collection.activity.analysisProgress', {
				analyzed: activity.analyzedCount,
				total: activity.folderTrackCount,
				percent: activity.analysisPercent
			})
		];
		if (activity.analyzingCount > 0 && activity.pendingCount > 0) {
			parts.push(
				activity.pendingCount === 1
					? t('collection.activity.analysisQueuedOne')
					: t('collection.activity.analysisQueued', { count: activity.pendingCount })
			);
		}
		return parts.join(' · ');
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

	const pausedText = $derived.by(() => {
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
</script>

{#if visible}
	<section
		role="status"
		aria-live="polite"
		aria-label={t('collection.activity.regionLabel')}
		data-collection-activity
		class="relative z-20 shrink-0 border-b border-fuchsia-400/15 bg-[linear-gradient(100deg,rgba(139,92,246,0.14),rgba(217,70,239,0.1)_55%,rgba(251,146,60,0.08))] px-3 py-2 lg:px-4 {className}"
	>
		<div
			class="mx-auto flex w-full max-w-[1600px] flex-wrap items-center gap-x-3 gap-y-1.5 text-[11px] sm:text-xs"
		>
			<span class="inline-flex min-w-0 shrink-0 items-center gap-2 font-semibold text-white">
				{#if activity.paused}
					<Pause class="h-3.5 w-3.5 shrink-0 text-amber-200" aria-hidden="true" />
				{:else}
					<LoaderCircle
						class="h-3.5 w-3.5 shrink-0 animate-spin text-fuchsia-200"
						aria-hidden="true"
					/>
				{/if}
				<span class="truncate">{primaryText}</span>
			</span>

			<div
				class="relative h-1.5 min-w-[120px] flex-1 overflow-hidden rounded-full bg-white/[0.08]"
				role="progressbar"
				aria-label={progressLabel}
				aria-valuemin="0"
				aria-valuemax="100"
				aria-valuenow={indeterminate ? undefined : progressValue}
				aria-valuetext={indeterminate ? t('collection.activity.indeterminate') : undefined}
			>
				{#if indeterminate}
					<div class="progress-indeterminate"></div>
				{:else}
					<div
						class="bg-accent-gradient h-full rounded-full transition-[width] duration-500"
						style="width: {progressValue}%"
					></div>
				{/if}
			</div>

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
