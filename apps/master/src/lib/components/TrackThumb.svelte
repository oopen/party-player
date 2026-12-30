<script lang="ts">
	import { artworkGradientClass, cn } from '@party-player/ui';
	import { initials } from '../ui';

	interface Props {
		baseUrl?: string;
		provider?: string | null;
		sourceId?: string | null;
		label?: string;
		class?: string;
		eager?: boolean;
	}

	let {
		baseUrl = '',
		provider = null,
		sourceId = null,
		label = '',
		class: className = '',
		eager = false
	}: Props = $props();

	// Load state is keyed by `src` so a late load/error event from a previous track can never
	// hide a newly loaded image, and no effect resets an image that already finished loading.
	let loadedSrc = $state<string | null>(null);
	let failedSrc = $state<string | null>(null);

	const src = $derived.by(() => {
		if (!baseUrl || !provider || !sourceId || provider === 'local') return null;
		return `${baseUrl.replace(/\/+$/, '')}/api/thumbnail/${encodeURIComponent(provider)}/${encodeURIComponent(sourceId)}`;
	});
	const loaded = $derived(Boolean(src) && loadedSrc === src && failedSrc !== src);
	const failed = $derived(Boolean(src) && failedSrc === src);
</script>

<div
	class={cn(
		'relative flex shrink-0 items-center justify-center overflow-hidden font-black text-white/90 uppercase select-none',
		artworkGradientClass(label || sourceId || 'track'),
		className
	)}
>
	<span class={loaded ? 'opacity-0' : 'opacity-100'}>
		{initials(label)}
	</span>
	{#if src && !failed}
		{#key src}
			<img
				{src}
				alt=""
				loading={eager ? 'eager' : 'lazy'}
				decoding="async"
				draggable="false"
				class="absolute inset-0 h-full w-full object-cover transition-opacity duration-200 {loaded
					? 'opacity-100'
					: 'opacity-0'}"
				onload={(event) => {
					const loadedUrl = (event.currentTarget as HTMLImageElement | null)?.getAttribute('src');
					if (!loadedUrl || loadedUrl !== src) return;
					loadedSrc = loadedUrl;
					failedSrc = null;
				}}
				onerror={(event) => {
					const failedUrl = (event.currentTarget as HTMLImageElement | null)?.getAttribute('src');
					if (!failedUrl || failedUrl !== src) return;
					failedSrc = failedUrl;
					if (loadedSrc === failedUrl) loadedSrc = null;
				}}
			/>
		{/key}
	{/if}
</div>
