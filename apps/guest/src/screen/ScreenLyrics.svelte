<script lang="ts">
	import { Music } from '@lucide/svelte';
	import { useI18n } from '@party-player/ui';
	import type { ScreenController } from '../lib/screen-state.svelte';

	let { controller }: { controller: ScreenController } = $props();
	const i18n = useI18n();

	const lines = $derived(controller.lyricsData?.lines ?? []);
	const synced = $derived(controller.lyricsStatus === 'synced');
	const plain = $derived(controller.lyricsStatus === 'plain');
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
	const isIdle = $derived(message !== '');
</script>

<section
	id="lyrics-panel"
	class="panel lyrics-panel {isIdle ? 'is-idle' : ''}"
	aria-label={i18n.t('screen.lyrics.panelLabel')}
>
	<div class="lyrics-head">
		<div class="panel-title-wrap">
			<span class="panel-icon" aria-hidden="true">
				<Music />
			</span>
			<div class="min-w-0">
				<p class="eyebrow">{i18n.t('screen.lyrics.title')}</p>
				<h2>{i18n.t('screen.lyrics.heading')}</h2>
			</div>
		</div>
		{#if controller.lyricsSource}
			<span class="count-pill lyrics-source">
				{i18n.t('screen.lyrics.via', { source: controller.lyricsSource })}
			</span>
		{/if}
	</div>
	<div class="lyrics-body" aria-live="polite">
		{#if message}
			<p class="lyrics-message">{message}</p>
		{:else}
			<ol class="lyrics-lines {plain ? 'is-plain' : ''}">
				{#each lines as line, index (index)}
					<li
						class="lyrics-line {synced && index === activeIndex ? 'is-active' : ''}"
						aria-current={synced && index === activeIndex ? 'true' : undefined}
					>
						{line.text.trim() ? line.text : '♪'}
					</li>
				{/each}
			</ol>
		{/if}
	</div>
</section>
