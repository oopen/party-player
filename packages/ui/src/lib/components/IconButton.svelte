<script lang="ts">
	import type { Snippet } from 'svelte';
	import type { HTMLButtonAttributes } from 'svelte/elements';
	import type { ButtonVariant } from '../types';
	import { cn } from '../utils';

	type Props = Omit<HTMLButtonAttributes, 'children' | 'class' | 'aria-label'> & {
		label: string;
		variant?: ButtonVariant;
		size?: 'sm' | 'md' | 'lg';
		class?: string;
		children?: Snippet;
	};

	let {
		label,
		variant = 'ghost',
		size = 'md',
		type = 'button',
		disabled = false,
		class: className = '',
		children,
		onclick,
		...rest
	}: Props = $props();

	const base =
		'inline-flex shrink-0 items-center justify-center rounded-full transition duration-150 ease-out focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:ring-offset-2 focus-visible:ring-offset-ink-950 disabled:pointer-events-none disabled:opacity-40 motion-reduce:transition-none';

	const variants: Record<ButtonVariant, string> = {
		primary: 'bg-accent-gradient text-white shadow-accent hover:brightness-110',
		secondary:
			'border border-white/10 bg-white/[0.06] text-white/90 hover:border-white/20 hover:bg-white/[0.11]',
		ghost: 'text-white/70 hover:bg-white/[0.07] hover:text-white',
		danger:
			'border border-rose-400/25 bg-rose-500/10 text-rose-100 hover:border-rose-400/45 hover:bg-rose-500/20',
		dangerGhost: 'text-rose-200/75 hover:bg-rose-500/15 hover:text-rose-100',
		success:
			'border border-emerald-400/25 bg-emerald-500/15 text-emerald-50 hover:border-emerald-400/45 hover:bg-emerald-500/25',
		sky: 'border border-sky-400/25 bg-sky-500/10 text-sky-100 hover:border-sky-400/40 hover:bg-sky-500/20'
	};

	const sizes = {
		sm: 'h-11 w-11',
		md: 'h-11 w-11',
		lg: 'h-12 w-12'
	} as const;
</script>

<button
	{type}
	{disabled}
	aria-label={label}
	title={label}
	class={cn(base, variants[variant], sizes[size], className)}
	{onclick}
	{...rest}
>
	{@render children?.()}
</button>
