<script lang="ts">
	import {
		providerLabel,
		qualityLabel,
		trackKey,
		type SearchSourceLike
	} from '@party-player/shared';
	import { useI18n } from '../i18n/svelte.svelte';
	import { cn } from '../utils';
	import Chip from './Chip.svelte';

	type Props = {
		sources: SearchSourceLike[];
		selectedKey?: string | null;
		onSelect?: (source: SearchSourceLike) => void;
		class?: string;
	};

	let { sources, selectedKey = null, onSelect, class: className = '' }: Props = $props();
	const i18n = useI18n();
	const validSources = $derived(
		sources.filter(
			(source) =>
				source &&
				typeof source.provider === 'string' &&
				source.provider.length > 0 &&
				typeof source.source_id === 'string' &&
				source.source_id.length > 0
		)
	);
	const activeKey = $derived(
		selectedKey ??
			(validSources[0] ? trackKey(validSources[0].provider, validSources[0].source_id) : null)
	);

	function labelFor(source: SearchSourceLike): string {
		const quality = qualityLabel(source.quality);
		return quality
			? `${providerLabel(source.provider)} · ${quality}`
			: providerLabel(source.provider);
	}
</script>

<div
	class={cn('flex flex-wrap items-center gap-1.5', className)}
	role="group"
	aria-label={i18n.t('discovery.sourcesLabel')}
>
	{#each validSources as source (trackKey(source.provider, source.source_id))}
		{@const key = trackKey(source.provider, source.source_id)}
		<Chip
			pressed={activeKey === key}
			aria-label={i18n.t('discovery.sourceUse', { provider: providerLabel(source.provider) })}
			title={i18n.t('discovery.sourceSelect', { title: labelFor(source) })}
			disabled={!onSelect}
			class="min-h-9 px-2.5 text-[11px]"
			onclick={() => onSelect?.(source)}
		>
			<span>{providerLabel(source.provider)}</span>
			{#if source.cached}
				<span class="text-[10px] text-sky-200">{i18n.t('badges.cached')}</span>
			{/if}
			{#if source.origin === 'folder' || source.provider === 'local'}
				<span class="text-[10px] text-emerald-200">{i18n.t('badges.local')}</span>
			{/if}
		</Chip>
	{/each}
</div>
