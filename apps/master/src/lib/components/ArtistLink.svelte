<script lang="ts">
	import { cleanArtist } from '../discovery';
	import { t } from '../i18n';

	interface Props {
		artist?: string | null;
		onopen: (artist: string) => void;
		class?: string;
	}

	let { artist = null, onopen, class: className = '' }: Props = $props();

	const cleaned = $derived(cleanArtist(artist));
</script>

{#if cleaned}
	<button
		type="button"
		class="inline max-w-full cursor-pointer truncate rounded bg-transparent p-0 text-left align-baseline text-inherit underline decoration-white/25 decoration-1 underline-offset-2 transition hover:text-white hover:decoration-fuchsia-300 focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:ring-offset-2 focus-visible:ring-offset-[#07060c] focus-visible:outline-none {className}"
		onclick={(event) => {
			event.stopPropagation();
			onopen(cleaned);
		}}
		aria-label={t('discovery.artistLink', { artist: cleaned })}
		title={t('discovery.artistLinkTitle', { artist: cleaned })}
	>
		{cleaned}
	</button>
{/if}
