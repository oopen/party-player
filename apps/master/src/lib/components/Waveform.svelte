<script lang="ts">
	interface Props {
		peaks?: number[];
		progress: number;
		interactive?: boolean;
		disabled?: boolean;
		label?: string;
		size?: 'sm' | 'md' | 'lg';
		onseek?: (ratio: number) => void;
	}

	let {
		peaks = [],
		progress,
		interactive = false,
		disabled = false,
		label = 'Track waveform',
		size = 'md',
		onseek
	}: Props = $props();

	let containerEl = $state<HTMLElement | null>(null);
	let dragRatio = $state<number | null>(null);
	let dragging = false;
	const gradientId = `wave-gradient-${Math.random().toString(36).slice(2)}`;

	const bars = $derived.by(() => {
		const values = peaks.map((value) => (Number.isFinite(value) ? value : 0));
		const list = values.length > 0 ? values : [0.1];
		return list.map((peak) => Math.max(5, Math.min(96, peak * 96)));
	});
	const displayPct = $derived.by(() => {
		const ratio = dragRatio ?? progress / 100;
		return Math.min(100, Math.max(0, ratio * 100));
	});
	const heightClass = $derived(size === 'lg' ? 'h-16' : size === 'sm' ? 'h-8' : 'h-12');

	function ratioFromEvent(event: PointerEvent | MouseEvent): number {
		if (!containerEl) return 0;
		const rect = containerEl.getBoundingClientRect();
		if (rect.width <= 0) return 0;
		return Math.min(1, Math.max(0, (event.clientX - rect.left) / rect.width));
	}

	function beginDrag(event: PointerEvent) {
		if (!interactive || disabled) return;
		dragging = true;
		dragRatio = ratioFromEvent(event);
		containerEl?.setPointerCapture(event.pointerId);
	}

	function moveDrag(event: PointerEvent) {
		if (!dragging) return;
		dragRatio = ratioFromEvent(event);
	}

	function endDrag(event: PointerEvent) {
		if (!dragging) return;
		dragging = false;
		const ratio = ratioFromEvent(event);
		dragRatio = null;
		if (containerEl?.hasPointerCapture(event.pointerId)) {
			containerEl.releasePointerCapture(event.pointerId);
		}
		if (onseek) onseek(ratio);
	}

	function cancelDrag(event: PointerEvent) {
		if (!dragging) return;
		dragging = false;
		dragRatio = null;
		if (containerEl?.hasPointerCapture(event.pointerId)) {
			containerEl.releasePointerCapture(event.pointerId);
		}
	}

	function handleKeydown(event: KeyboardEvent) {
		if (!interactive || disabled || !onseek) return;
		const current = Math.min(1, Math.max(0, progress / 100));
		let target: number | null = null;
		if (event.key === 'ArrowRight' || event.key === 'ArrowUp') target = current + 0.05;
		else if (event.key === 'ArrowLeft' || event.key === 'ArrowDown') target = current - 0.05;
		else if (event.key === 'Home') target = 0;
		else if (event.key === 'End') target = 1;
		if (target == null) return;
		event.preventDefault();
		onseek(Math.min(1, Math.max(0, target)));
	}
</script>

{#snippet waveLayers(played: boolean)}
	<svg
		viewBox="0 0 {bars.length} 100"
		preserveAspectRatio="none"
		class="h-full w-full {played ? '' : 'text-white/[0.17]'}"
		aria-hidden="true"
	>
		{#if played}
			<defs>
				<linearGradient id={gradientId} x1="0%" y1="0%" x2="100%" y2="0%">
					<stop offset="0%" stop-color="#8b5cf6" />
					<stop offset="55%" stop-color="#e879f9" />
					<stop offset="100%" stop-color="#fb923c" />
				</linearGradient>
			</defs>
		{/if}
		{#each bars as height, index (index)}
			<rect
				x={index + 0.16}
				y={(100 - height) / 2}
				width="0.68"
				height={height}
				fill={played ? `url(#${gradientId})` : 'currentColor'}
			/>
		{/each}
	</svg>
{/snippet}

{#if interactive}
	<button
		bind:this={containerEl}
		type="button"
		class="relative block w-full touch-none overflow-hidden rounded-xl {heightClass} {disabled
			? 'cursor-default opacity-70'
			: 'cursor-pointer'}"
		role="slider"
		aria-label={label}
		aria-valuemin={0}
		aria-valuemax={100}
		aria-valuenow={Math.round(displayPct)}
		aria-disabled={disabled}
		disabled={disabled}
		onpointerdown={beginDrag}
		onpointermove={moveDrag}
		onpointerup={endDrag}
		onpointercancel={cancelDrag}
		onkeydown={handleKeydown}
	>
		{@render waveLayers(false)}
		<div
			class="pointer-events-none absolute inset-0"
			style="clip-path: inset(0 {100 - displayPct}% 0 0);"
		>
			{@render waveLayers(true)}
		</div>
		<span
			class="pointer-events-none absolute inset-y-1 w-[2px] rounded-full bg-white/85 shadow-[0_0_8px_rgba(255,255,255,0.55)]"
			style="left: {displayPct}%;"
		></span>
	</button>
{:else}
	<div
		class="relative w-full overflow-hidden rounded-xl {heightClass}"
		role="img"
		aria-label={label}
	>
		{@render waveLayers(false)}
		<div
			class="pointer-events-none absolute inset-0"
			style="clip-path: inset(0 {100 - displayPct}% 0 0);"
		>
			{@render waveLayers(true)}
		</div>
	</div>
{/if}
