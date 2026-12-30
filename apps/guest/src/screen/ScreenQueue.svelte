<script lang="ts">
	import { onMount } from 'svelte';
	import { QueueList, Surface, useI18n } from '@party-player/ui';
	import type { ScreenController } from '../lib/screen-state.svelte';

	let { controller }: { controller: ScreenController } = $props();
	const i18n = useI18n();
	let queueLimit = $state(6);

	function updateLimit() {
		if (typeof window === 'undefined') return;
		const height = window.innerHeight || 900;
		queueLimit = height >= 1000 ? 7 : height >= 860 ? 5 : height >= 740 ? 4 : 3;
	}

	onMount(() => {
		updateLimit();
		window.addEventListener('resize', updateLimit);
		return () => window.removeEventListener('resize', updateLimit);
	});

	const queue = $derived(controller.snapshot?.pending_proposals ?? []);
	const visible = $derived(queue.slice(0, queueLimit));
	const currentRound = $derived(controller.snapshot?.current_round?.number ?? null);
	const contextRound = $derived.by(() => {
		if (currentRound != null) return currentRound;
		const first = queue[0];
		return first && typeof first.round === 'number' ? first.round : null;
	});
	const nextName = $derived(queue[0]?.display_name?.trim() || null);
	const context = $derived.by(() => {
		if (contextRound != null) {
			const base = i18n.t('screen.queue.contextRound', { round: contextRound });
			return nextName
				? `${base} · ${i18n.t('screen.queue.contextNext', { name: nextName })}`
				: `${base} · ${i18n.t('screen.queue.contextEmpty')}`;
		}
		return nextName
			? `${i18n.t('screen.queue.startingSoon')} · ${i18n.t('screen.queue.contextNext', { name: nextName })}`
			: i18n.t('screen.queue.waiting');
	});
	const hiddenCount = $derived(Math.max(0, queue.length - visible.length));
</script>

<Surface
	tone="panel"
	class="flex min-h-0 flex-col p-4"
	aria-label={i18n.t('screen.queue.listLabel')}
>
	<div class="flex flex-wrap items-center justify-between gap-2">
		<div>
			<h2 class="text-sm font-semibold text-white">{i18n.t('screen.queue.title')}</h2>
			<p class="mt-0.5 text-[11px] text-white/45">{context}</p>
		</div>
		<span
			class="rounded-full border border-white/10 bg-white/[0.05] px-2.5 py-1 text-[11px] font-semibold text-white/60"
		>
			{i18n.t('screen.queue.count', { count: queue.length })}
		</span>
	</div>
	<div class="mt-3">
		<QueueList
			proposals={visible}
			{currentRound}
			hostLabel={controller.snapshot?.host_label?.trim() || i18n.t('common.host')}
			emptyTitle={i18n.t('screen.queue.empty')}
			emptyDescription={i18n.t('screen.queue.empty')}
		/>
		{#if hiddenCount > 0}
			<p class="mt-2 text-center text-[11px] text-white/40">
				{i18n.t('screen.queue.more', { count: hiddenCount })}
			</p>
		{/if}
	</div>
</Surface>
