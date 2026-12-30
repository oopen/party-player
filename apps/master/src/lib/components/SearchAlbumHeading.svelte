<script lang="ts">
	import { ChevronDown } from '@lucide/svelte';
	import type { SearchOrigin } from '../api';
	import { t } from '../i18n';
	import ArtistLink from './ArtistLink.svelte';
	import SearchSourceBadges from './SearchSourceBadges.svelte';
	import TrackThumb from './TrackThumb.svelte';

	interface Props {
		album: string;
		artist: string | null;
		trackCount: number;
		year?: number | null;
		baseUrl?: string;
		provider?: string | null;
		sourceId?: string | null;
		bodyId: string;
		expanded: boolean;
		ontoggle: () => void;
		onopenartist: (artist: string) => void;
		cached?: boolean;
		local?: boolean;
		origin?: SearchOrigin | null;
	}

	let {
		album,
		artist,
		trackCount,
		year = null,
		baseUrl = '',
		provider = null,
		sourceId = null,
		bodyId,
		expanded,
		ontoggle,
		onopenartist,
		cached = false,
		local = false,
		origin = null
	}: Props = $props();
</script>

<div class="flex min-w-0 items-center gap-2.5 p-1 sm:gap-3">
	<TrackThumb
		{baseUrl}
		{provider}
		{sourceId}
		label={album}
		class="h-12 w-12 rounded-xl text-sm sm:h-14 sm:w-14 sm:rounded-2xl sm:text-base"
	/>
	<div class="min-w-0 flex-1">
		<button
			type="button"
			class="flex max-w-full min-w-0 items-center gap-1.5 rounded-lg text-left focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
			aria-expanded={expanded}
			aria-controls={bodyId}
			title={t('discovery.albumToggle', { album })}
			onclick={ontoggle}
		>
			<span class="truncate text-sm font-extrabold tracking-tight text-white">{album}</span>
			<ChevronDown
				class="h-3.5 w-3.5 shrink-0 text-white/45 transition {expanded ? 'rotate-180' : ''}"
				aria-hidden="true"
			/>
		</button>
		<div
			class="mt-0.5 flex min-w-0 flex-wrap items-center gap-x-1.5 gap-y-0.5 text-[11px] text-white/50"
		>
			{#if artist}
				<ArtistLink {artist} onopen={onopenartist} class="max-w-[14rem] text-white/70" />
				<span aria-hidden="true" class="text-white/25">·</span>
			{/if}
			<span class="shrink-0">
				{trackCount === 1
					? t('discovery.albumTrackCountOne')
					: t('discovery.albumTrackCount', { count: trackCount })}
			</span>
			{#if year}
				<span aria-hidden="true" class="text-white/25">·</span>
				<span class="shrink-0 font-mono text-[10px] tabular-nums">{year}</span>
			{/if}
			<SearchSourceBadges {cached} {local} {origin} compact />
		</div>
	</div>
</div>
