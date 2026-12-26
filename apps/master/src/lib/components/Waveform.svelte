<script lang="ts">
	interface Props {
		peaks?: number[];
		progress: number;
		interactive?: boolean;
		disabled?: boolean;
		loading?: boolean;
		label?: string;
		title?: string;
		size?: 'sm' | 'md' | 'lg';
		onseek?: (ratio: number) => void;
	}

	let {
		peaks = [],
		progress,
		interactive = false,
		disabled = false,
		loading = false,
		label = 'Track waveform',
		title = undefined,
		size = 'md',
		onseek
	}: Props = $props();

	let containerEl = $state<HTMLElement | null>(null);
	let dragRatio = $state<number | null>(null);
	let dragging = false;
	const gradientId = `wave-gradient-${Math.random().toString(36).slice(2)}`;

	const hasPeaks = $derived(
		peaks.length > 0 && peaks.some((value) => Number.isFinite(value) && value > 0)
	);
	const bars = $derived.by(() => {
		if (!hasPeaks) return [];
		return peaks.map((value) => {
			const peak = Number.isFinite(value) ? Math.min(1, Math.max(0, value)) : 0;
			return Math.max(8, Math.min(96, peak * 96));
		});
	});
	const placeholderBars = $derived(
		Array.from({ length: 64 }, (_, index) => {
			const wave = Math.abs(Math.sin(index * 0.42) * 0.24 + Math.sin(index * 0.17) * 0.14);
			return 22 + Math.round(wave * 100);
		})
	);
	const displayPct = $derived.by(() => {
		const ratio = dragRatio ?? progress / 100;
		return Math.min(100, Math.max(0, Number.isFinite(ratio) ? ratio * 100 : 0));
	});
	const heightClass = $derived(
		size === 'lg' ? 'h-12 sm:h-16' : size === 'sm' ? 'h-7' : 'h-9 sm:h-10'
	);
	const showPlaceholder = $derived(loading && !hasPeaks);
	const showLinearFallback = $derived(!showPlaceholder && !hasPeaks);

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
		if (onseek && !disabled) onseek(ratio);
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
		class="h-full w-full {played ? '' : 'text-white/[0.34]'}"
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
				rx="0.25"
				fill={played ? `url(#${gradientId})` : 'currentColor'}
			/>
		{/each}
	</svg>
{/snippet}

{#snippet content()}
	{#if showPlaceholder}
		<div
			class="relative flex w-full items-center justify-center overflow-hidden rounded-xl border border-white/[0.05] bg-white/[0.025] {heightClass}"
		>
			<svg viewBox="0 0 64 100" preserveAspectRatio="none" class="h-full w-full text-white/[0.13]" aria-hidden="true">
				{#each placeholderBars as height, index (index)}
					<rect
						x={index + 0.2}
						y={(100 - height) / 2}
						width="0.6"
						height={height}
						rx="0.3"
						fill="currentColor"
					/>
				{/each}
			</svg>
			{#if size !== 'sm'}
				<span
					class="absolute inset-0 flex items-center justify-center text-[10px] font-semibold tracking-[0.14em] text-white/45 uppercase"
				>
					Analyzing waveform…
				</span>
			{/if}
		</div>
	{:else if showLinearFallback}
		<div class="relative flex h-full w-full items-center" aria-hidden="true">
			<div class="relative h-1.5 w-full overflow-hidden rounded-full bg-white/[0.12]">
				<div
					class="bg-accent-gradient h-full rounded-full transition-[width] duration-150"
					style="width: {displayPct}%;"
				></div>
			</div>
			{#if interactive}
				<span
					class="pointer-events-none absolute top-1/2 h-3.5 w-3.5 -translate-x-1/2 -translate-y-1/2 rounded-full border border-white/70 bg-white shadow-[0_0_12px_rgba(255,255,255,0.5)]"
					style="left: {displayPct}%;"
				></span>
			{/if}
		</div>
	{:else}
		{@render waveLayers(false)}
		<div
			class="pointer-events-none absolute inset-0"
			style="clip-path: inset(0 {100 - displayPct}% 0 0);"
		>
			{@render waveLayers(true)}
		</div>
		{#if interactive}
			<span
				class="pointer-events-none absolute inset-y-0.5 w-[2px] rounded-full bg-white/85 shadow-[0_0_8px_rgba(255,255,255,0.55)]"
				style="left: {displayPct}%;"
			></span>
		{/if}
	{/if}
{/snippet}

{#if interactive}
	<button
		bind:this={containerEl}
		type="button"
		class="relative block w-full touch-none overflow-hidden rounded-xl {showPlaceholder
			? ''
			: heightClass} {disabled ? 'cursor-default opacity-70' : 'cursor-pointer'}"
		role="slider"
		aria-label={label}
		title={title}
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
		{@render content()}
	</button>
{:else}
	<div
		class="relative w-full overflow-hidden rounded-xl {showPlaceholder ? '' : heightClass}"
		role={showPlaceholder ? 'status' : 'img'}
		aria-label={showPlaceholder ? 'Analyzing waveform' : label}
		title={title}
	>
		{@render content()}
	</div>
{/if}
