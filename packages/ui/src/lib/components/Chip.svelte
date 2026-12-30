<script lang="ts">
	import type { Snippet } from 'svelte';
	import type { HTMLButtonAttributes } from 'svelte/elements';
	import { cn } from '../utils';

	type Props = Omit<HTMLButtonAttributes, 'children' | 'class'> & {
		pressed?: boolean;
		class?: string;
		children?: Snippet;
	};

	let {
		pressed = false,
		disabled = false,
		type = 'button',
		class: className = '',
		children,
		onclick,
		...rest
	}: Props = $props();
</script>

<button
	{type}
	{disabled}
	aria-pressed={pressed ? 'true' : 'false'}
	class={cn(
		'inline-flex min-h-11 shrink-0 items-center gap-1.5 rounded-full border px-3.5 text-xs font-semibold transition duration-150 ease-out focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:ring-offset-2 focus-visible:ring-offset-ink-950 focus-visible:outline-none disabled:pointer-events-none disabled:opacity-40 motion-reduce:transition-none sm:min-h-9',
		pressed
			? 'border-fuchsia-400/45 bg-fuchsia-500/20 text-fuchsia-50'
			: 'border-white/10 bg-white/[0.04] text-white/70 hover:border-white/20 hover:bg-white/[0.08] hover:text-white',
		className
	)}
	{onclick}
	{...rest}
>
	{@render children?.()}
</button>
