<script lang="ts">
	import type { HTMLInputAttributes } from 'svelte/elements';
	import { cn } from '../utils';

	type Props = Omit<HTMLInputAttributes, 'value' | 'class'> & {
		label?: string;
		hint?: string;
		error?: string;
		hideLabel?: boolean;
		class?: string;
		value?: string;
	};

	let {
		id,
		label,
		hint,
		error,
		hideLabel = false,
		class: className = '',
		value = $bindable(''),
		...rest
	}: Props = $props();

	const uid = $props.id();
	const inputId = $derived(id ?? `pp-input-${uid}`);
	const hintId = $derived(hint ? `${inputId}-hint` : undefined);
	const errorId = $derived(error ? `${inputId}-error` : undefined);
	const describedBy = $derived([errorId, hintId].filter(Boolean).join(' ') || undefined);
</script>

<div class={cn('flex flex-col gap-1.5', className)}>
	{#if label}
		<label
			for={inputId}
			class={cn(
				'block text-[11px] font-semibold tracking-[0.16em] text-white/50 uppercase',
				hideLabel && 'sr-only'
			)}
		>
			{label}
		</label>
	{/if}
	<input
		id={inputId}
		bind:value
		class="min-h-11 w-full rounded-2xl border border-white/10 bg-black/25 px-4 py-2.5 text-sm text-white transition outline-none placeholder:text-white/30 focus:border-fuchsia-400/60 focus:ring-2 focus:ring-fuchsia-400/20 aria-[invalid=true]:border-rose-400/60 motion-reduce:transition-none"
		aria-invalid={error ? 'true' : undefined}
		aria-describedby={describedBy}
		{...rest}
	/>
	{#if error}
		<p id={errorId} class="text-xs text-rose-200" role="alert">{error}</p>
	{:else if hint}
		<p id={hintId} class="text-xs text-white/50">{hint}</p>
	{/if}
</div>
