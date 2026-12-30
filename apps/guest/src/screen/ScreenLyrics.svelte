<script lang="ts">
	import { Surface, useI18n } from '@party-player/ui';
	import type { ScreenController } from '../lib/screen-state.svelte';

	let { controller }: { controller: ScreenController } = $props();
	const i18n = useI18n();

	const lines = $derived(controller.lyricsData?.lines ?? []);
	const synced = $derived(controller.lyricsStatus === 'synced');
	const activeIndex = $derived.by(() => {
		if (!synced || lines.length === 0) return -1;
		const position = controller.currentPosition();
		if (position == null) return 0;
		let active = -1;
		for (let index = 0; index < lines.length; index += 1) {
			const at = lines[index]?.time_secs;
			if (typeof at !== 'number') continue;
			if (at <= position + 0.05) active = index;
			else break;
		}
		return active >= 0 ? active : 0;
	});

	const message = $derived.by(() => {
		switch (controller.lyricsStatus) {
			case 'idle':
				return i18n.t('screen.lyrics.idle');
			case 'loading':
				return i18n.t('screen.lyrics.loading');
			case 'error':
				return i18n.t('screen.lyrics.error');
			case 'instrumental':
				return i18n.t('screen.lyrics.instrumental');
			case 'not_found':
				return i18n.t('screen.lyrics.notFound', {
					source: controller.lyricsSource || 'LRCLIB'
				});
			default:
				return lines.length === 0 ? i18n.t('screen.lyrics.noLyrics') : '';
		}
	});
</script>

<Surface
	tone="panel"
	class="flex min-h-0 flex-col p-4"
	aria-label={i18n.t('screen.lyrics.panelLabel')}
>
	<div class="flex items-center justify-between gap-2">
		<h2 class="text-sm font-semibold text-white">{i18n.t('screen.lyrics.title')}</h2>
		{#if controller.lyricsSource}
			<span class="text-[11px] text-white/40">
				{i18n.t('screen.lyrics.via', { source: controller.lyricsSource })}
			</span>
		{/if}
	</div>
	{#if message}
		<p class="mt-3 text-sm text-white/50">{message}</p>
	{:else}
		<ol
			class="pp-scroll mt-3 flex max-h-[36dvh] min-h-0 flex-col gap-1.5 pr-1 lg:max-h-none lg:flex-1"
		>
			{#each lines as line, index (index)}
				<li
					class={synced && index === activeIndex
						? 'rounded-xl bg-fuchsia-500/15 px-2 py-1 text-base font-semibold text-white lg:text-lg'
						: 'px-2 py-1 text-sm text-white/50 lg:text-base'}
					aria-current={synced && index === activeIndex ? 'true' : undefined}
				>
					{line.text.trim() ? line.text : '♪'}
				</li>
			{/each}
		</ol>
	{/if}
</Surface>
