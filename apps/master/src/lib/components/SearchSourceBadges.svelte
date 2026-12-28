<script lang="ts">
	import { FolderOpen, HardDrive } from '@lucide/svelte';

	interface Props {
		cached?: boolean;
		local?: boolean;
		compact?: boolean;
		class?: string;
	}

	let { cached = false, local = false, compact = false, class: className = '' }: Props = $props();
</script>

{#if cached || local}
	<span class="inline-flex min-w-0 flex-wrap items-center gap-1 {className}">
		{#if cached}
			<span
				class="inline-flex shrink-0 items-center gap-1 rounded-full border border-sky-400/25 bg-sky-500/10 font-bold tracking-wide text-sky-100 uppercase {compact
					? 'px-1.5 py-0.5 text-[9px]'
					: 'px-2 py-0.5 text-[9.5px]'}"
				title="Audio is already cached on this device"
			>
				<HardDrive class={compact ? 'h-2.5 w-2.5' : 'h-3 w-3'} aria-hidden="true" />
				Cached
			</span>
		{/if}
		{#if local}
			<span
				class="inline-flex shrink-0 items-center gap-1 rounded-full border border-violet-400/25 bg-violet-500/10 font-bold tracking-wide text-violet-100 uppercase {compact
					? 'px-1.5 py-0.5 text-[9px]'
					: 'px-2 py-0.5 text-[9.5px]'}"
				title="Local folder track"
			>
				<FolderOpen class={compact ? 'h-2.5 w-2.5' : 'h-3 w-3'} aria-hidden="true" />
				Local
			</span>
		{/if}
	</span>
{/if}
