<script lang="ts">
	import { artworkGradientClass, cn, initials } from '../utils';
	import {
		artworkUrl,
		artworkVariantSize,
		artworkState,
		rememberArtworkState
	} from '../artwork-cache';

	type Props = {
		provider?: string | null;
		sourceId?: string | null;
		title?: string | null;
		variant?: 'sm' | 'md' | 'lg' | 'xl';
		width?: number;
		height?: number;
		eager?: boolean;
		alt?: string;
		class?: string;
		imgClass?: string;
	};

	let {
		provider,
		sourceId,
		title,
		variant = 'md',
		width,
		height,
		eager = false,
		alt = '',
		class: className = '',
		imgClass = ''
	}: Props = $props();

	const size = $derived(width ?? height ?? artworkVariantSize(variant));
	const legacyUrl = $derived(artworkUrl(provider, sourceId));
	const webpUrl = $derived(artworkUrl(provider, sourceId, { size: variant, format: 'webp' }));
	const fallbackInitials = $derived(title && title.trim() ? initials(title) : '♪');
	let failedUrl = $state<string | null>(null);
	let loadedUrl = $state<string | null>(null);

	$effect(() => {
		const url = legacyUrl;
		if (!url) {
			failedUrl = null;
			loadedUrl = null;
			return;
		}
		const state = artworkState(url);
		loadedUrl = state === 'loaded' ? url : null;
		failedUrl = state === 'error' ? url : null;
	});

	function handleLoad() {
		if (!legacyUrl) return;
		loadedUrl = legacyUrl;
		rememberArtworkState(legacyUrl, 'loaded');
	}

	function handleError() {
		if (!legacyUrl) return;
		failedUrl = legacyUrl;
		rememberArtworkState(legacyUrl, 'error');
	}
</script>

<div
	class={cn(
		'relative isolate flex shrink-0 items-center justify-center overflow-hidden bg-ink-800 text-white',
		artworkGradientClass(title || sourceId || 'track'),
		className
	)}
>
	<span
		class={cn(
			'pointer-events-none font-bold tracking-tight text-white/85 select-none',
			variant === 'sm' && 'text-xs',
			variant === 'md' && 'text-sm',
			(variant === 'lg' || variant === 'xl') && 'text-2xl'
		)}
		aria-hidden="true"
	>
		{fallbackInitials}
	</span>
	{#if legacyUrl && failedUrl !== legacyUrl}
		<picture class="absolute inset-0 block h-full w-full">
			{#if webpUrl}
				<source type="image/webp" srcset={webpUrl} />
			{/if}
			<img
				src={legacyUrl}
				{alt}
				width={size}
				height={size}
				loading={eager ? 'eager' : 'lazy'}
				decoding="async"
				fetchpriority={eager ? 'high' : undefined}
				class={cn(
					'h-full w-full object-cover transition-opacity duration-150 motion-reduce:transition-none',
					loadedUrl === legacyUrl ? 'opacity-100' : 'opacity-0',
					imgClass
				)}
				onload={handleLoad}
				onerror={handleError}
			/>
		</picture>
	{/if}
</div>
