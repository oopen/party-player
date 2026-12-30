<script lang="ts">
	import { FolderOpen, HardDrive } from '@lucide/svelte';
	import { useI18n } from '../i18n/svelte.svelte';
	import { cn } from '../utils';

	type Props = {
		cached?: boolean;
		local?: boolean;
		origin?: string | null;
		showNotCached?: boolean;
		class?: string;
	};

	let {
		cached = false,
		local = false,
		origin = null,
		showNotCached = false,
		class: className = ''
	}: Props = $props();

	const i18n = useI18n();
	const isLocal = $derived(local || origin === 'folder');
	const isCached = $derived(cached || origin === 'cache');
</script>

<span
	class={cn('inline-flex flex-wrap items-center gap-1', className)}
	role="group"
	aria-label={i18n.t('badges.groupLabel')}
>
	{#if isLocal}
		<span
			class="inline-flex items-center gap-1 rounded-full border border-emerald-400/25 bg-emerald-500/15 px-2 py-0.5 text-[10px] font-semibold text-emerald-100"
			title={i18n.t('badges.localAria')}
			aria-label={i18n.t('badges.localAria')}
		>
			<FolderOpen class="h-3 w-3" aria-hidden="true" />
			{i18n.t('badges.local')}
		</span>
	{/if}
	{#if isCached}
		<span
			class="inline-flex items-center gap-1 rounded-full border border-sky-400/25 bg-sky-500/15 px-2 py-0.5 text-[10px] font-semibold text-sky-100"
			title={i18n.t('badges.cachedAria')}
			aria-label={i18n.t('badges.cachedAria')}
		>
			<HardDrive class="h-3 w-3" aria-hidden="true" />
			{i18n.t('badges.cached')}
		</span>
	{:else if showNotCached}
		<span
			class="inline-flex items-center rounded-full border border-white/10 bg-white/[0.05] px-2 py-0.5 text-[10px] font-semibold text-white/50"
			title={i18n.t('badges.notCachedTitle')}
		>
			{i18n.t('badges.notCached')}
		</span>
	{/if}
</span>
