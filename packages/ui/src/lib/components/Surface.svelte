<script lang="ts">
	import type { Snippet } from 'svelte';
	import type { HTMLAttributes } from 'svelte/elements';
	import { cn } from '../utils';

	type Props = Omit<HTMLAttributes<HTMLElement>, 'class' | 'children'> & {
		as?: 'div' | 'section' | 'article' | 'aside' | 'li' | 'main';
		tone?: 'panel' | 'solid' | 'subtle';
		class?: string;
		children?: Snippet;
	};

	let { as = 'div', tone = 'panel', class: className = '', children, ...rest }: Props = $props();

	const tones = {
		panel: 'panel',
		solid: 'rounded-3xl border border-white/10 bg-ink-900 shadow-panel',
		subtle: 'rounded-2xl border border-white/[0.07] bg-white/[0.04]'
	} as const;
</script>

<svelte:element this={as} class={cn(tones[tone], className)} {...rest}>
	{@render children?.()}
</svelte:element>
