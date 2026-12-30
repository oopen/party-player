<script lang="ts">
	import { Volume1, Volume2, VolumeX } from '@lucide/svelte';

	interface Props {
		/** Current volume, normalized `0..1`. */
		value: number;
		oninput: (value: number) => void;
		oncommit?: () => void;
		disabled?: boolean;
		label?: string;
		showValue?: boolean;
	}

	let {
		value,
		oninput,
		oncommit,
		disabled = false,
		label = 'Volume',
		showValue = true
	}: Props = $props();

	const pct = $derived(Math.round(Math.min(1, Math.max(0, value)) * 100));

	function handleInput(event: Event) {
		const target = event.currentTarget as HTMLInputElement;
		oninput(Number(target.value) / 100);
	}

	function toggleMute() {
		oninput(pct > 0 ? 0 : 0.7);
		oncommit?.();
	}
</script>

<div class="flex w-full items-center gap-2.5">
	<button
		type="button"
		class="flex h-9 w-9 shrink-0 items-center justify-center rounded-full text-white/55 transition hover:bg-white/[0.08] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:pointer-events-none disabled:opacity-40"
		onclick={toggleMute}
		{disabled}
		aria-label={pct > 0 ? 'Mute' : 'Unmute'}
		title={pct > 0 ? 'Mute' : 'Unmute'}
	>
		{#if pct === 0}
			<VolumeX class="h-[18px] w-[18px]" />
		{:else if pct < 50}
			<Volume1 class="h-[18px] w-[18px]" />
		{:else}
			<Volume2 class="h-[18px] w-[18px]" />
		{/if}
	</button>
	<input
		class="range min-w-0 flex-1"
		type="range"
		min="0"
		max="100"
		step="1"
		value={pct}
		style="--fill: {pct}%"
		oninput={handleInput}
		onchange={() => oncommit?.()}
		onpointerup={() => oncommit?.()}
		onpointercancel={() => oncommit?.()}
		{disabled}
		aria-label={label}
		aria-valuetext="{pct} percent"
	/>
	{#if showValue}
		<span class="w-9 shrink-0 text-right font-mono text-[11px] text-white/65 tabular-nums">
			{pct}%
		</span>
	{/if}
</div>
