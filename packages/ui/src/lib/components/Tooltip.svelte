<script lang="ts">
	import type { Snippet } from 'svelte';
	import { cn } from '../utils';

	type Props = {
		label: string;
		side?: 'top' | 'bottom';
		class?: string;
		children?: Snippet;
	};

	let { label, side = 'top', class: className = '', children }: Props = $props();
	const uid = $props.id();
	const sideClass = $derived(
		side === 'top'
			? 'bottom-full left-1/2 mb-2 -translate-x-1/2'
			: 'top-full left-1/2 mt-2 -translate-x-1/2'
	);
</script>

<span class={cn('group relative inline-flex', className)}>
	<span aria-describedby={uid} class="inline-flex">
		{@render children?.()}
	</span>
	<span
		id={uid}
		role="tooltip"
		class={cn(
			'pointer-events-none absolute z-50 rounded-lg border border-white/10 bg-ink-800 px-2 py-1 text-[11px] font-medium whitespace-nowrap text-white/90 opacity-0 shadow-panel transition-opacity duration-150 group-focus-within:opacity-100 group-hover:opacity-100 motion-reduce:transition-none',
			sideClass
		)}
	>
		{label}
	</span>
</span>
