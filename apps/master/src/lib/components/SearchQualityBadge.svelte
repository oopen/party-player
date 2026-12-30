<script lang="ts">
	import { LoaderCircle } from '@lucide/svelte';
	import type { QualityInfo } from '../api';
	import { qualityLabelDescriptor } from '../discovery';
	import { t } from '../i18n';

	interface Props {
		quality?: QualityInfo | null;
		loading?: boolean;
		unavailable?: boolean;
		showUnavailable?: boolean;
		compact?: boolean;
		class?: string;
	}

	let {
		quality = null,
		loading = false,
		unavailable = false,
		showUnavailable = true,
		compact = false,
		class: className = ''
	}: Props = $props();

	const descriptor = $derived(qualityLabelDescriptor(quality));
	const label = $derived(descriptor ? t(descriptor.key, descriptor.params) : null);
	const sizeClass = $derived(compact ? 'px-1.5 py-0.5 text-[9px]' : 'px-2 py-0.5 text-[10px]');
</script>

{#if label}
	<span
		class="inline-flex max-w-full shrink-0 items-center gap-1 rounded-full border border-emerald-400/20 bg-emerald-500/10 font-semibold tracking-wide text-emerald-50 {sizeClass} {className}"
		title={t('quality.resolvedLabel', { label })}
		aria-label={t('quality.resolvedLabel', { label })}
	>
		<span class="truncate">{label}</span>
	</span>
{:else if loading}
	<span
		class="inline-flex shrink-0 items-center gap-1 rounded-full border border-white/[0.08] bg-white/[0.04] font-medium text-white/45 {sizeClass} {className}"
		role={compact ? undefined : 'status'}
		aria-label={t('quality.loadingAria')}
		title={t('quality.loadingAria')}
	>
		<LoaderCircle class="h-2.5 w-2.5 animate-spin" aria-hidden="true" />
		{#if !compact}
			<span>{t('quality.loading')}</span>
		{/if}
	</span>
{:else if unavailable && showUnavailable}
	<span
		class="inline-flex shrink-0 items-center rounded-full border border-white/[0.08] bg-white/[0.04] font-medium text-white/40 {sizeClass} {className}"
		title={t('quality.unavailable')}
		aria-label={t('quality.unavailable')}
	>
		{t('quality.unavailable')}
	</span>
{/if}
