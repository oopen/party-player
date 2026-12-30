<script lang="ts">
	import { cn } from '../utils';

	type Props = {
		value?: number;
		min?: number;
		max?: number;
		step?: number;
		label: string;
		hideLabel?: boolean;
		disabled?: boolean;
		valueText?: string;
		class?: string;
		onInput?: (value: number) => void;
		onChange?: (value: number) => void;
	};

	let {
		value = $bindable(0),
		min = 0,
		max = 100,
		step = 1,
		label,
		hideLabel = false,
		disabled = false,
		valueText,
		class: className = '',
		onInput,
		onChange
	}: Props = $props();

	const uid = $props.id();
	const inputId = `pp-slider-${uid}`;
	let inputEl: HTMLInputElement | undefined = $state();

	const percent = $derived(
		max === min ? 0 : Math.max(0, Math.min(100, ((value - min) / (max - min)) * 100))
	);

	$effect(() => {
		if (inputEl) inputEl.style.setProperty('--fill', `${percent}%`);
	});

	function handleInput(event: Event) {
		const next = Number((event.currentTarget as HTMLInputElement).value);
		value = next;
		onInput?.(next);
	}

	function handleChange(event: Event) {
		onChange?.(Number((event.currentTarget as HTMLInputElement).value));
	}
</script>

<div class={cn('flex flex-col gap-1.5', className)}>
	<label
		for={inputId}
		class={cn(
			'text-[11px] font-semibold tracking-[0.16em] text-white/50 uppercase',
			hideLabel && 'sr-only'
		)}
	>
		{label}
	</label>
	<input
		bind:this={inputEl}
		id={inputId}
		type="range"
		{min}
		{max}
		{step}
		{disabled}
		{value}
		aria-valuetext={valueText}
		class="pp-range"
		oninput={handleInput}
		onchange={handleChange}
	/>
</div>
