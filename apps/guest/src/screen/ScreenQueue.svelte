<script lang="ts">
	import { onMount } from 'svelte';
	import { List } from '@lucide/svelte';
	import { QueueList, useI18n } from '@party-player/ui';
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

<aside class="side">
	<section class="panel queue-panel" aria-label={i18n.t('screen.queue.listLabel')}>
		<div class="panel-head">
			<div class="panel-title-wrap">
				<span class="panel-icon" aria-hidden="true">
					<List />
				</span>
				<div class="min-w-0">
					<h2>{i18n.t('screen.queue.title')}</h2>
					<p class="panel-sub">{context}</p>
				</div>
			</div>
			<span class="count-pill">{i18n.t('screen.queue.count', { count: queue.length })}</span>
		</div>
		<div class="queue-list-wrap">
			{#if queue.length === 0}
				<div class="queue-empty">
					<List aria-hidden="true" />
					<p>{i18n.t('screen.queue.emptyTitle')}</p>
					<span>{i18n.t('screen.queue.emptyText')}</span>
				</div>
			{:else}
				<QueueList
					proposals={visible}
					{currentRound}
					hostLabel={controller.snapshot?.host_label?.trim() || i18n.t('common.host')}
					showEmpty={false}
				/>
				{#if hiddenCount > 0}
					<p class="queue-more">{i18n.t('screen.queue.more', { count: hiddenCount })}</p>
				{/if}
			{/if}
		</div>
	</section>
</aside>
