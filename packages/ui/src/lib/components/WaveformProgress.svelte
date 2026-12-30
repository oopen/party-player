<script lang="ts">
	import { clamp01 } from '@party-player/shared';
	import { cn } from '../utils';
	import Progress from './Progress.svelte';

	type Props = {
		peaks: number[];
		progress: number;
		label: string;
		valueText?: string;
		interactive?: boolean;
		onSeek?: (fraction: number) => void;
		maxBars?: number;
		class?: string;
	};

	let {
		peaks,
		progress,
		label,
		valueText,
		interactive = false,
		onSeek,
		maxBars = 96,
		class: className = ''
	}: Props = $props();

	let rootEl: HTMLDivElement | undefined = $state();
	const safeProgress = $derived(clamp01(progress));
	const canInteract = $derived(interactive && Boolean(onSeek));
	const bars = $derived.by(() => {
		const source = Array.isArray(peaks) ? peaks : [];
		if (source.length === 0) return [];
		const count = Math.max(1, Math.min(maxBars, source.length));
		const values: number[] = [];
		for (let index = 0; index < count; index += 1) {
			const sourceIndex = Math.min(source.length - 1, Math.floor((index / count) * source.length));
			const raw = Number(source[sourceIndex]);
			values.push(Number.isFinite(raw) ? clamp01(raw) : 0);
		}
		return values;
	});

	function seekFromClientX(clientX: number) {
		if (!onSeek || !rootEl) return;
		const rect = rootEl.getBoundingClientRect();
		if (rect.width <= 0) return;
		onSeek(clamp01((clientX - rect.left) / rect.width));
	}

	function handleClick(event: MouseEvent) {
		if (!canInteract) return;
		seekFromClientX(event.clientX);
	}

	function handleKeydown(event: KeyboardEvent) {
		if (!canInteract || !onSeek) return;
		let next = safeProgress;
		if (event.key === 'ArrowRight' || event.key === 'ArrowUp') next = clamp01(safeProgress + 0.05);
		else if (event.key === 'ArrowLeft' || event.key === 'ArrowDown')
			next = clamp01(safeProgress - 0.05);
		else if (event.key === 'Home') next = 0;
		else if (event.key === 'End') next = 1;
		else return;
		event.preventDefault();
		onSeek(next);
	}
</script>

{#if bars.length === 0}
	<Progress value={safeProgress * 100} max={100} {label} {valueText} class={className} />
{:else}
	<div
		bind:this={rootEl}
		role={canInteract ? 'slider' : 'progressbar'}
		tabindex={canInteract ? 0 : undefined}
		aria-label={label}
		aria-valuemin={0}
		aria-valuemax={100}
		aria-valuenow={Math.round(safeProgress * 100)}
		aria-valuetext={valueText}
		class={cn(
			'relative h-12 w-full overflow-hidden rounded-lg select-none focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none',
			canInteract && 'cursor-pointer',
			className
		)}
		onclick={handleClick}
		onkeydown={handleKeydown}
	>
		<svg
			viewBox="0 0 100 32"
			preserveAspectRatio="none"
			class="h-full w-full"
			aria-hidden="true"
			focusable="false"
		>
			{#each bars as peak, index (index)}
				{@const barWidth = 100 / bars.length}
				{@const height = Math.max(2, peak * 28)}
				<rect
					x={index * barWidth + barWidth * 0.18}
					y={16 - height / 2}
					width={barWidth * 0.64}
					{height}
					rx={barWidth * 0.2}
					class={(index + 0.5) / bars.length <= safeProgress ? 'fill-fuchsia-400' : 'fill-white/25'}
				/>
			{/each}
		</svg>
	</div>
{/if}
