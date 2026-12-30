<script lang="ts">
	import type { Snippet } from 'svelte';
	import { artworkUrl } from '../artwork-cache';
	import { artworkGradientClass, cn } from '../utils';

	type Props = {
		provider?: string | null;
		sourceId?: string | null;
		title?: string | null;
		class?: string;
		children?: Snippet;
	};

	let { provider, sourceId, title, class: className = '', children }: Props = $props();
	const url = $derived(artworkUrl(provider, sourceId));
</script>

<div
	class={cn('pointer-events-none absolute inset-0 overflow-hidden', className)}
	aria-hidden="true"
>
	<div
		class={cn('absolute inset-0 opacity-80', artworkGradientClass(title || sourceId || 'track'))}
	></div>
	{#if url}
		<img
			src={url}
			alt=""
			loading="lazy"
			decoding="async"
			class="absolute inset-0 h-full w-full scale-105 object-cover opacity-20"
		/>
	{/if}
	<div class="absolute inset-0 bg-gradient-to-b from-ink-950/80 via-ink-950/90 to-ink-950"></div>
	{@render children?.()}
</div>
