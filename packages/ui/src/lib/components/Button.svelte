<script lang="ts">
	import type { Snippet } from 'svelte';
	import type { HTMLButtonAttributes } from 'svelte/elements';
	import type { ButtonSize, ButtonVariant } from '../types';
	import { cn } from '../utils';
	import Spinner from './Spinner.svelte';

	type Props = Omit<HTMLButtonAttributes, 'children' | 'class'> & {
		variant?: ButtonVariant;
		size?: ButtonSize;
		loading?: boolean;
		class?: string;
		ariaLabel?: string;
		children?: Snippet;
	};

	let {
		variant = 'secondary',
		size = 'md',
		type = 'button',
		disabled = false,
		loading = false,
		class: className = '',
		ariaLabel,
		children,
		onclick,
		...rest
	}: Props = $props();

	const base =
		'inline-flex shrink-0 select-none items-center justify-center gap-1.5 whitespace-nowrap font-semibold transition duration-150 ease-out focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:ring-offset-2 focus-visible:ring-offset-ink-950 disabled:pointer-events-none disabled:opacity-40 active:scale-[0.97] motion-reduce:transition-none motion-reduce:active:scale-100';

	const variants: Record<ButtonVariant, string> = {
		primary: 'bg-accent-gradient text-white shadow-accent hover:brightness-110',
		secondary:
			'border border-white/10 bg-white/[0.06] text-white/90 hover:border-white/20 hover:bg-white/[0.11]',
		ghost: 'text-white/65 hover:bg-white/[0.07] hover:text-white',
		danger:
			'border border-rose-400/25 bg-rose-500/10 text-rose-100 hover:border-rose-400/45 hover:bg-rose-500/20',
		dangerGhost: 'text-rose-200/75 hover:bg-rose-500/15 hover:text-rose-100',
		success:
			'border border-emerald-400/25 bg-emerald-500/15 text-emerald-50 hover:border-emerald-400/45 hover:bg-emerald-500/25',
		sky: 'border border-sky-400/25 bg-sky-500/10 text-sky-100 hover:border-sky-400/40 hover:bg-sky-500/20'
	};

	const sizes: Record<ButtonSize, string> = {
		xs: 'min-h-8 rounded-full px-2.5 text-[11px]',
		sm: 'min-h-11 rounded-full px-3.5 text-[13px] sm:min-h-9',
		md: 'min-h-11 rounded-full px-4 text-sm',
		lg: 'min-h-12 rounded-full px-5 text-sm',
		icon: 'h-11 w-11 rounded-full',
		iconSm: 'h-10 w-10 rounded-full'
	};
</script>

<button
	{type}
	disabled={disabled || loading}
	aria-label={ariaLabel}
	aria-busy={loading ? 'true' : undefined}
	class={cn(base, variants[variant], sizes[size], className)}
	{onclick}
	{...rest}
>
	{#if loading}
		<Spinner size="sm" label="" />
	{/if}
	{@render children?.()}
</button>
