<script lang="ts">
	import { cn } from '../utils';

	type Props = {
		value?: number | null;
		max?: number;
		label: string;
		valueText?: string;
		indeterminate?: boolean;
		tone?: 'accent' | 'success' | 'warning' | 'danger';
		class?: string;
	};

	let {
		value = 0,
		max = 100,
		label,
		valueText,
		indeterminate = false,
		tone = 'accent',
		class: className = ''
	}: Props = $props();

	let rootEl: HTMLDivElement | undefined = $state();
	const safeMax = $derived(max > 0 ? max : 100);
	const clamped = $derived(
		typeof value === 'number' && Number.isFinite(value) ? Math.min(safeMax, Math.max(0, value)) : 0
	);
	const percent = $derived(indeterminate ? 35 : (clamped / safeMax) * 100);

	$effect(() => {
		if (rootEl) rootEl.style.setProperty('--pp-progress', `${percent}%`);
	});

	const tones = {
		accent: 'bg-accent-gradient',
		success: 'bg-emerald-400',
		warning: 'bg-amber-400',
		danger: 'bg-rose-400'
	} as const;
</script>

<div
	bind:this={rootEl}
	role="progressbar"
	aria-label={label}
	aria-valuemin={0}
	aria-valuemax={indeterminate ? undefined : safeMax}
	aria-valuenow={indeterminate ? undefined : Math.round(clamped)}
	aria-valuetext={valueText}
	class={cn('relative h-1.5 w-full overflow-hidden rounded-full bg-white/[0.1]', className)}
>
	<span
		class={cn('pp-progress-fill absolute inset-y-0 left-0 rounded-full', tones[tone])}
		aria-hidden="true"
	></span>
</div>
