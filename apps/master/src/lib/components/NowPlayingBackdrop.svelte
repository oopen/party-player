<script lang="ts">
	import { artworkGradientClass, cn } from '@party-player/ui';

	interface Props {
		baseUrl?: string;
		provider?: string | null;
		sourceId?: string | null;
		label?: string;
		class?: string;
	}

	let {
		baseUrl = '',
		provider = null,
		sourceId = null,
		label = '',
		class: className = ''
	}: Props = $props();

	let loadedSrc = $state<string | null>(null);

	const src = $derived.by(() => {
		if (!baseUrl || !provider || !sourceId || provider === 'local') return null;
		return `${baseUrl.replace(/\/+$/, '')}/api/thumbnail/${encodeURIComponent(provider)}/${encodeURIComponent(sourceId)}`;
	});
	const loaded = $derived(Boolean(src) && loadedSrc === src);
</script>

<div
	class={cn('pointer-events-none absolute inset-0 overflow-hidden', className)}
	aria-hidden="true"
>
	<div class={cn('absolute inset-0', artworkGradientClass(label || sourceId || 'track'))}></div>
	{#if src}
		{#key src}
			<img
				{src}
				alt=""
				loading="eager"
				decoding="async"
				draggable="false"
				class="absolute inset-0 h-full w-full object-cover transition-opacity duration-300 {loaded
					? 'opacity-100'
					: 'opacity-0'}"
				onload={(event) => {
					const loadedUrl = (event.currentTarget as HTMLImageElement | null)?.getAttribute('src');
					if (loadedUrl && loadedUrl === src) loadedSrc = loadedUrl;
				}}
				onerror={(event) => {
					const failedUrl = (event.currentTarget as HTMLImageElement | null)?.getAttribute('src');
					if (failedUrl && failedUrl === src && loadedSrc === failedUrl) loadedSrc = null;
				}}
			/>
		{/key}
	{/if}
	<!-- Dark readable overlay (no blur: cheap on CPU and keeps text crisp). -->
	<div
		class="absolute inset-0 bg-[linear-gradient(120deg,rgba(7,6,12,0.94)_0%,rgba(7,6,12,0.8)_55%,rgba(7,6,12,0.68)_100%)]"
	></div>
</div>
