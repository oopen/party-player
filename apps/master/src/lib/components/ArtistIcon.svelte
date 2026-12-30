<script lang="ts">
	import { artistMonogram } from '../discovery';
	import { t } from '../i18n';

	type ArtistIconSize = 'xs' | 'sm' | 'md' | 'lg';

	interface Props {
		name?: string | null;
		provider?: string | null;
		iconUrl?: string | null;
		baseUrl?: string;
		size?: ArtistIconSize;
		class?: string;
	}

	let {
		name = '',
		provider = null,
		iconUrl = null,
		baseUrl = '',
		size = 'md',
		class: className = ''
	}: Props = $props();

	const SIZES: Record<ArtistIconSize, string> = {
		xs: 'h-5 w-5 text-[8px]',
		sm: 'h-7 w-7 text-[10px]',
		md: 'h-8 w-8 text-[11px]',
		lg: 'h-9 w-9 text-xs'
	};

	let loadedSrc = $state<string | null>(null);
	let failedSrc = $state<string | null>(null);

	const normalizedProvider = $derived((provider ?? '').trim().toLowerCase());
	const providerLabel = $derived.by(() => {
		if (normalizedProvider === 'youtube') return 'YouTube';
		if (normalizedProvider === 'soundcloud') return 'SoundCloud';
		if (normalizedProvider === 'local') return 'Local';
		return '';
	});
	const displayName = $derived((name ?? '').trim() || providerLabel || 'artist');

	// Only same-origin/host-proxied cached avatar routes are ever loaded. External URLs
	// are rejected here rather than hotlinked from the Master window.
	const resolvedSrc = $derived.by<string | null>(() => {
		const raw = typeof iconUrl === 'string' ? iconUrl.trim() : '';
		if (!raw) return null;
		const base = (baseUrl ?? '').trim().replace(/\/+$/, '');
		if (raw.startsWith('/')) {
			return base ? `${base}${raw}` : null;
		}
		try {
			const url = new URL(raw);
			if (url.protocol !== 'http:' && url.protocol !== 'https:') return null;
			if (typeof window !== 'undefined' && url.origin === window.location.origin) {
				return url.toString();
			}
			if (base) {
				const allowed = new URL(base);
				if (url.origin === allowed.origin) return url.toString();
			}
		} catch {
			return null;
		}
		return null;
	});

	const loaded = $derived(
		Boolean(resolvedSrc) && loadedSrc === resolvedSrc && failedSrc !== resolvedSrc
	);
	const failed = $derived(Boolean(resolvedSrc) && failedSrc === resolvedSrc);
	const showImage = $derived(Boolean(resolvedSrc) && !failed);
	const monogram = $derived(artistMonogram(displayName));
	const accessibleLabel = $derived(
		showImage
			? t('discovery.suggestions.artistIcon', { artist: displayName })
			: providerLabel
				? t('discovery.suggestions.providerIcon', { provider: providerLabel })
				: t('discovery.suggestions.monogram', { artist: displayName })
	);
	const providerTone = $derived(
		normalizedProvider === 'youtube'
			? 'text-rose-200'
			: normalizedProvider === 'soundcloud'
				? 'text-orange-200'
				: normalizedProvider === 'local'
					? 'text-violet-200'
					: 'text-white/70'
	);
</script>

<span
	class="relative inline-flex shrink-0 items-center justify-center overflow-hidden rounded-full border border-white/[0.08] bg-white/[0.05] font-bold tracking-wide uppercase select-none {SIZES[
		size
	]} {className}"
	role="img"
	aria-label={accessibleLabel}
	title={accessibleLabel}
>
	{#if showImage && resolvedSrc}
		{#key resolvedSrc}
			<img
				src={resolvedSrc}
				alt=""
				loading="lazy"
				decoding="async"
				draggable="false"
				class="absolute inset-0 h-full w-full object-cover transition-opacity duration-200 {loaded
					? 'opacity-100'
					: 'opacity-0'}"
				onload={(event) => {
					const loadedUrl = (event.currentTarget as HTMLImageElement | null)?.getAttribute('src');
					if (!loadedUrl || loadedUrl !== resolvedSrc) return;
					loadedSrc = loadedUrl;
					failedSrc = null;
				}}
				onerror={(event) => {
					const failedUrl = (event.currentTarget as HTMLImageElement | null)?.getAttribute('src');
					if (!failedUrl || failedUrl !== resolvedSrc) return;
					failedSrc = failedUrl;
					if (loadedSrc === failedUrl) loadedSrc = null;
				}}
			/>
		{/key}
	{/if}
	{#if !loaded || !showImage}
		{#if normalizedProvider === 'youtube'}
			<span
				class="flex h-full w-full items-center justify-center {providerTone}"
				aria-hidden="true"
			>
				<svg viewBox="0 0 24 24" class="h-[64%] w-[64%]" fill="none">
					<rect x="2" y="5" width="20" height="14" rx="4" fill="currentColor" opacity="0.92"></rect>
					<path d="M10 9.1v5.8l5.2-2.9L10 9.1Z" fill="#0a0812"></path>
				</svg>
			</span>
		{:else if normalizedProvider === 'soundcloud'}
			<span
				class="flex h-full w-full items-center justify-center {providerTone}"
				aria-hidden="true"
			>
				<svg viewBox="0 0 24 24" class="h-[68%] w-[68%]" fill="none">
					<path
						d="M7.4 17h8.4a3.8 3.8 0 0 0 .58-7.56A5.3 5.3 0 0 0 6.2 10.7 3.2 3.2 0 0 0 7.4 17Z"
						fill="currentColor"
						opacity="0.92"
					></path>
				</svg>
			</span>
		{:else if normalizedProvider === 'local'}
			<span
				class="flex h-full w-full items-center justify-center {providerTone}"
				aria-hidden="true"
			>
				<svg viewBox="0 0 24 24" class="h-[62%] w-[62%]" fill="none">
					<path
						d="M3.5 7.5A2 2 0 0 1 5.5 5.5h3.7l1.8 2h7.5a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2v-9Z"
						fill="currentColor"
						opacity="0.92"
					></path>
				</svg>
			</span>
		{:else}
			<span aria-hidden="true">{monogram}</span>
		{/if}
	{/if}
</span>
