<script lang="ts">
	import { FolderOpen, HardDrive } from '@lucide/svelte';
	import type { SearchOrigin } from '../api';
	import { t } from '../i18n';

	interface Props {
		cached?: boolean;
		local?: boolean;
		origin?: SearchOrigin | null;
		compact?: boolean;
		class?: string;
	}

	let {
		cached = false,
		local = false,
		origin = null,
		compact = false,
		class: className = ''
	}: Props = $props();

	const showCached = $derived(Boolean(cached || origin === 'cache'));
	const showLocal = $derived(Boolean(local || origin === 'folder'));
</script>

{#if showCached || showLocal}
	<span class="inline-flex min-w-0 flex-wrap items-center gap-1 {className}">
		{#if showCached}
			<span
				class="inline-flex shrink-0 items-center gap-1 rounded-full border border-sky-400/25 bg-sky-500/10 font-bold tracking-wide text-sky-100 uppercase {compact
					? 'px-1.5 py-0.5 text-[9px]'
					: 'px-2 py-0.5 text-[9.5px]'}"
				title={t('badges.cached.title')}
			>
				<HardDrive class={compact ? 'h-2.5 w-2.5' : 'h-3 w-3'} aria-hidden="true" />
				{t('badges.cached.label')}
			</span>
		{/if}
		{#if showLocal}
			<span
				class="inline-flex shrink-0 items-center gap-1 rounded-full border border-violet-400/25 bg-violet-500/10 font-bold tracking-wide text-violet-100 uppercase {compact
					? 'px-1.5 py-0.5 text-[9px]'
					: 'px-2 py-0.5 text-[9.5px]'}"
				title={t('badges.local.title')}
			>
				<FolderOpen class={compact ? 'h-2.5 w-2.5' : 'h-3 w-3'} aria-hidden="true" />
				{t('badges.local.label')}
			</span>
		{/if}
	</span>
{/if}
