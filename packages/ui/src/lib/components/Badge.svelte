<script lang="ts">
	import type { Snippet } from 'svelte';
	import type { BadgeTone } from '../types';
	import { cn } from '../utils';

	type Props = {
		tone?: BadgeTone;
		label?: string;
		title?: string;
		class?: string;
		children?: Snippet;
	};

	let { tone = 'neutral', label, title, class: className = '', children }: Props = $props();

	const tones: Record<BadgeTone, string> = {
		neutral: 'border-white/[0.08] bg-white/[0.05] text-white/70',
		accent: 'border-fuchsia-400/25 bg-fuchsia-500/15 text-fuchsia-100',
		emerald: 'border-emerald-400/25 bg-emerald-500/15 text-emerald-100',
		amber: 'border-amber-400/25 bg-amber-500/15 text-amber-100',
		rose: 'border-rose-400/25 bg-rose-500/15 text-rose-100',
		sky: 'border-sky-400/25 bg-sky-500/15 text-sky-100',
		fuchsia: 'border-fuchsia-400/25 bg-fuchsia-500/15 text-fuchsia-100',
		violet: 'border-violet-400/25 bg-violet-500/15 text-violet-100'
	};
</script>

<span
	class={cn(
		'inline-flex items-center gap-1 rounded-full border px-2.5 py-1 text-[11px] leading-none font-semibold',
		tones[tone],
		className
	)}
	aria-label={label}
	title={title ?? label}
>
	{@render children?.()}
</span>
