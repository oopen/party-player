<script lang="ts">
	import { artworkGradient, initials } from '../ui';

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

	let loaded = $state(false);
	let failed = $state(false);

	const src = $derived.by(() => {
		if (!baseUrl || !provider || !sourceId) return null;
		return `${baseUrl.replace(/\/+$/, '')}/api/thumbnail/${encodeURIComponent(provider)}/${encodeURIComponent(sourceId)}`;
	});

	$effect(() => {
		void src;
		loaded = false;
		failed = false;
	});
</script>

<div
	class="relative flex shrink-0 items-center justify-center overflow-hidden bg-gradient-to-br font-black text-white/90 uppercase select-none {className}"
	style="background-image: {artworkGradient(label || sourceId || 'track')};"
>
	<span class={src && loaded && !failed ? 'opacity-0' : 'opacity-100'}>
		{initials(label)}
	</span>
	{#if src && !failed}
		<img
			{src}
			alt=""
			loading={eager ? 'eager' : 'lazy'}
			decoding="async"
			class="absolute inset-0 h-full w-full object-cover transition-opacity duration-200 {loaded
				? 'opacity-100'
				: 'opacity-0'}"
			onload={() => {
				loaded = true;
			}}
			onerror={() => {
				failed = true;
				loaded = false;
			}}
		/>
	{/if}
</div>
