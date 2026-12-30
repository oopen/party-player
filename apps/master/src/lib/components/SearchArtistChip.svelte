<script lang="ts">
	import { X } from '@lucide/svelte';
	import { t } from '../i18n';
	import ArtistIcon from './ArtistIcon.svelte';

	interface Props {
		artist: string;
		provider?: string | null;
		iconUrl?: string | null;
		baseUrl?: string;
		onremove: () => void;
		class?: string;
	}

	let {
		artist,
		provider = null,
		iconUrl = null,
		baseUrl = '',
		onremove,
		class: className = ''
	}: Props = $props();
</script>

<div
	class="inline-flex max-w-full min-w-0 items-center gap-1.5 rounded-full border border-fuchsia-300/25 bg-fuchsia-500/10 py-1 pr-0.5 pl-1.5 text-xs text-fuchsia-50 {className}"
	role="group"
	aria-label={t('discovery.artistChipLabel', { artist })}
>
	<ArtistIcon name={artist} {provider} {iconUrl} {baseUrl} size="xs" />
	<span class="max-w-[12rem] min-w-0 truncate font-semibold">{artist}</span>
	<button
		type="button"
		class="flex h-8 w-8 shrink-0 items-center justify-center rounded-full text-fuchsia-100/75 transition hover:bg-white/10 hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-300 focus-visible:outline-none"
		onclick={(event) => {
			event.stopPropagation();
			onremove();
		}}
		aria-label={t('discovery.artistChipRemove', { artist })}
		title={t('discovery.artistChipRemoveTitle')}
	>
		<X class="h-3.5 w-3.5" aria-hidden="true" />
	</button>
</div>
