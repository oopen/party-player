<script lang="ts">
	import { formatDuration } from '../api';

	interface MixMarkers {
		startSecs: number;
		endSecs: number;
		incomingPlayAtSecs: number;
		overlapSecs: number;
		style: string;
		failed?: boolean;
	}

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
		onUnavailable?: () => void;
		mixMarkers?: MixMarkers | null;
		durationSecs?: number | null;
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
		onseek,
		onUnavailable,
		mixMarkers = null,
		durationSecs = null
	}: Props = $props();

	let containerEl = $state<HTMLElement | null>(null);
	let dragRatio = $state<number | null>(null);
	let dragging = false;
	let activePointerId: number | null = null;
	let suppressClick = false;
	let suppressClickTimer: ReturnType<typeof setTimeout> | undefined;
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
	const displayPct = $derived.by(() => {
		const ratio = dragRatio ?? progress / 100;
		return Math.min(100, Math.max(0, Number.isFinite(ratio) ? ratio * 100 : 0));
	});
	const valueText = $derived(
		durationSecs && durationSecs > 0
			? `${formatDuration((displayPct / 100) * durationSecs)} of ${formatDuration(durationSecs)}`
			: undefined
	);
	const heightClass = $derived(size === 'lg' ? 'h-12 sm:h-16' : size === 'sm' ? 'h-7' : 'h-10');
	const showLinearFallback = $derived(!hasPeaks);
	const linearTrackClass = $derived(
		size === 'lg' ? 'h-3.5 sm:h-4' : size === 'sm' ? 'h-2.5' : 'h-3'
	);
	const knobClass = $derived(
		size === 'lg' ? 'h-5 w-5' : size === 'sm' ? 'h-4 w-4' : 'h-4 w-4 sm:h-[18px] sm:w-[18px]'
	);
	const mixWindow = $derived.by(() => {
		const markers = mixMarkers;
		if (!markers || markers.failed) return null;
		const duration = durationSecs;
		if (duration == null || !Number.isFinite(duration) || duration <= 0) return null;
		if (!Number.isFinite(markers.startSecs) || !Number.isFinite(markers.endSecs)) return null;
		const clampSecs = (value: number) =>
			Math.min(duration, Math.max(0, Number.isFinite(value) ? value : 0));
		const startSecs = clampSecs(markers.startSecs);
		const endSecs = clampSecs(markers.endSecs);
		if (endSecs <= startSecs) return null;
		const incomingPlayAtSecs = clampSecs(markers.incomingPlayAtSecs);
		const overlapSecs =
			typeof markers.overlapSecs === 'number' && Number.isFinite(markers.overlapSecs)
				? Math.max(0, markers.overlapSecs)
				: 0;
		const startPct = (startSecs / duration) * 100;
		const endPct = (endSecs / duration) * 100;
		const incomingPct = (incomingPlayAtSecs / duration) * 100;
		const style = markers.style ?? '';
		const isOverlapStyle =
			overlapSecs > 0.05 || /crossfade|blend|echo|bass_swap|filter_sweep|downbeat_cut/i.test(style);
		return {
			startSecs,
			endSecs,
			incomingPlayAtSecs,
			startPct,
			endPct,
			incomingPct,
			overlapSecs,
			isOverlapStyle,
			showIncoming:
				Math.abs(incomingPct - startPct) > 0.25 && Math.abs(incomingPct - endPct) > 0.25,
			title: `Auto-DJ mix window ${formatDuration(startSecs)} to ${formatDuration(endSecs)}; overlap ${overlapSecs.toFixed(1)}s`
		};
	});
	const mixZoneClass = $derived(
		mixWindow?.isOverlapStyle ? 'bg-fuchsia-400/15' : 'bg-amber-400/15'
	);
	const mixEdgeClass = $derived(
		mixWindow?.isOverlapStyle ? 'bg-fuchsia-200/75' : 'bg-amber-200/75'
	);
	const mixIncomingClass = $derived(
		mixWindow?.isOverlapStyle ? 'border-fuchsia-100/60' : 'border-amber-100/60'
	);
	const mixLabelClass = $derived(
		mixWindow?.isOverlapStyle
			? 'bg-fuchsia-950/40 text-fuchsia-100/80'
			: 'bg-amber-950/40 text-amber-100/80'
	);

	function ratioFromEvent(event: PointerEvent | MouseEvent): number {
		if (!containerEl) return 0;
		const rect = containerEl.getBoundingClientRect();
		if (rect.width <= 0) return 0;
		return Math.min(1, Math.max(0, (event.clientX - rect.left) / rect.width));
	}

	function releasePointer(pointerId: number) {
		const element = containerEl;
		if (!element) return;
		try {
			if (
				typeof element.hasPointerCapture === 'function' &&
				typeof element.releasePointerCapture === 'function' &&
				element.hasPointerCapture(pointerId)
			) {
				element.releasePointerCapture(pointerId);
			}
		} catch {
			// Pointer capture is best-effort in environments without an active pointer.
		}
	}

	function clearSuppressClick() {
		suppressClick = false;
		if (suppressClickTimer) {
			clearTimeout(suppressClickTimer);
			suppressClickTimer = undefined;
		}
	}

	function notifyUnavailable() {
		onUnavailable?.();
	}

	function commitSeek(ratio: number) {
		if (disabled) {
			notifyUnavailable();
			return;
		}
		if (onseek) onseek(Math.min(1, Math.max(0, ratio)));
	}

	function beginDrag(event: PointerEvent) {
		if (!interactive || disabled) return;
		if (event.pointerType === 'mouse' && event.button !== 0) return;
		if (dragging && activePointerId != null) return;
		clearSuppressClick();
		dragging = true;
		activePointerId = event.pointerId;
		dragRatio = ratioFromEvent(event);
		const element = containerEl;
		if (element && typeof element.setPointerCapture === 'function') {
			try {
				element.setPointerCapture(event.pointerId);
			} catch {
				// Pointer capture is best-effort in environments without an active pointer.
			}
		}
	}

	function moveDrag(event: PointerEvent) {
		if (!dragging || activePointerId !== event.pointerId) return;
		dragRatio = ratioFromEvent(event);
	}

	function finishDrag(event: PointerEvent, allowSeek: boolean) {
		if (!dragging || activePointerId !== event.pointerId) return;
		const ratio = ratioFromEvent(event);
		const pointerId = activePointerId;
		dragging = false;
		activePointerId = null;
		dragRatio = null;
		if (pointerId != null) releasePointer(pointerId);
		if (!allowSeek) return;
		if (disabled) return;
		if (onseek) {
			onseek(ratio);
			// A click event usually follows pointerup; suppress that duplicate while still
			// allowing non-pointer click fallbacks to work.
			suppressClick = true;
			if (suppressClickTimer) clearTimeout(suppressClickTimer);
			suppressClickTimer = setTimeout(() => {
				suppressClick = false;
				suppressClickTimer = undefined;
			}, 400);
		}
	}

	function cancelDrag(event?: PointerEvent) {
		if (!dragging) return;
		if (event && activePointerId != null && event.pointerId !== activePointerId) return;
		const pointerId = activePointerId;
		dragging = false;
		activePointerId = null;
		dragRatio = null;
		if (pointerId != null) releasePointer(pointerId);
	}

	function handleClick(event: MouseEvent) {
		if (!interactive) return;
		if (suppressClick) {
			clearSuppressClick();
			return;
		}
		if (disabled) {
			notifyUnavailable();
			return;
		}
		commitSeek(ratioFromEvent(event));
	}

	function handleKeydown(event: KeyboardEvent) {
		if (!interactive) return;
		if (event.key === 'Enter' || event.key === ' ') {
			clearSuppressClick();
			return;
		}
		const seekKeys = ['ArrowRight', 'ArrowUp', 'ArrowLeft', 'ArrowDown', 'Home', 'End'];
		if (!seekKeys.includes(event.key)) return;
		if (disabled) {
			event.preventDefault();
			notifyUnavailable();
			return;
		}
		if (!onseek) return;
		const current = Math.min(1, Math.max(0, progress / 100));
		let target: number | null = null;
		if (event.key === 'ArrowRight' || event.key === 'ArrowUp') target = current + 0.05;
		else if (event.key === 'ArrowLeft' || event.key === 'ArrowDown') target = current - 0.05;
		else if (event.key === 'Home') target = 0;
		else if (event.key === 'End') target = 1;
		if (target == null) return;
		event.preventDefault();
		commitSeek(target);
	}

	$effect(() => {
		if (typeof window === 'undefined') return;
		const handleWindowPointerUp = (event: PointerEvent) => {
			if (dragging && activePointerId === event.pointerId) finishDrag(event, true);
		};
		const handleWindowPointerCancel = (event: PointerEvent) => {
			if (dragging && activePointerId === event.pointerId) cancelDrag(event);
		};
		window.addEventListener('pointerup', handleWindowPointerUp);
		window.addEventListener('pointercancel', handleWindowPointerCancel);
		return () => {
			window.removeEventListener('pointerup', handleWindowPointerUp);
			window.removeEventListener('pointercancel', handleWindowPointerCancel);
			if (suppressClickTimer) {
				clearTimeout(suppressClickTimer);
				suppressClickTimer = undefined;
			}
		};
	});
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
				{height}
				rx="0.25"
				fill={played ? `url(#${gradientId})` : 'currentColor'}
			/>
		{/each}
	</svg>
{/snippet}

{#snippet mixOverlay()}
	{#if mixWindow}
		<div
			class="pointer-events-none absolute inset-0 z-[1]"
			role="img"
			aria-label={mixWindow.title}
			title={mixWindow.title}
		>
			<div
				class="absolute inset-y-0 {mixZoneClass}"
				style="left: {mixWindow.startPct}%; width: {mixWindow.endPct - mixWindow.startPct}%;"
			>
				{#if size === 'lg'}
					<span
						class="pointer-events-none absolute top-0.5 right-1 rounded-sm px-1 text-[8px] leading-tight font-bold tracking-[0.08em] uppercase select-none {mixLabelClass}"
						aria-hidden="true"
					>
						Mix
					</span>
				{/if}
			</div>
			<div
				class="absolute inset-y-0 w-[2px] -translate-x-1/2 rounded-full {mixEdgeClass}"
				style="left: {mixWindow.startPct}%;"
			></div>
			<div
				class="absolute inset-y-0 w-[2px] -translate-x-1/2 rounded-full {mixEdgeClass}"
				style="left: {mixWindow.endPct}%;"
			></div>
			{#if mixWindow.showIncoming}
				<div
					class="absolute inset-y-0 border-l border-dashed {mixIncomingClass}"
					style="left: {mixWindow.incomingPct}%;"
				></div>
			{/if}
		</div>
	{/if}
{/snippet}

{#snippet content()}
	{#if showLinearFallback}
		<div class="relative flex h-full w-full items-center" aria-hidden="true">
			<div class="relative w-full overflow-hidden rounded-full bg-white/[0.12] {linearTrackClass}">
				<div
					class="bg-accent-gradient h-full rounded-full transition-[width] duration-150"
					style="width: {displayPct}%;"
				></div>
			</div>
			{#if interactive}
				<span
					class="pointer-events-none absolute top-1/2 -translate-x-1/2 -translate-y-1/2 rounded-full border border-white/70 bg-white shadow-[0_0_12px_rgba(255,255,255,0.5)] {knobClass}"
					style="left: {displayPct}%;"
				></span>
			{/if}
		</div>
		{#if loading && size !== 'sm'}
			<span
				class="pointer-events-none absolute top-0.5 right-1.5 text-[10px] leading-none font-semibold tracking-[0.1em] text-white/60 uppercase select-none"
			>
				Analyzing waveform…
			</span>
		{/if}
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
	{@render mixOverlay()}
{/snippet}

{#if interactive}
	<button
		bind:this={containerEl}
		type="button"
		class="relative block w-full touch-none overflow-hidden rounded-xl select-none {heightClass} {disabled
			? 'cursor-default opacity-70'
			: 'cursor-pointer'}"
		role="slider"
		aria-label={label}
		{title}
		aria-orientation="horizontal"
		aria-valuemin={0}
		aria-valuemax={100}
		aria-valuenow={Math.round(displayPct)}
		aria-valuetext={valueText}
		aria-disabled={disabled}
		aria-busy={loading && showLinearFallback}
		onpointerdown={beginDrag}
		onpointermove={moveDrag}
		onpointerup={(event) => finishDrag(event, true)}
		onpointercancel={(event) => cancelDrag(event)}
		onlostpointercapture={() => cancelDrag()}
		onclick={handleClick}
		onkeydown={handleKeydown}
	>
		{@render content()}
	</button>
{:else}
	<div
		class="relative w-full overflow-hidden rounded-xl select-none {heightClass}"
		role={showLinearFallback ? 'progressbar' : 'img'}
		aria-label={label}
		{title}
		aria-valuemin={showLinearFallback ? 0 : undefined}
		aria-valuemax={showLinearFallback ? 100 : undefined}
		aria-valuenow={showLinearFallback ? Math.round(displayPct) : undefined}
		aria-valuetext={showLinearFallback ? valueText : undefined}
		aria-busy={loading && showLinearFallback}
	>
		{@render content()}
	</div>
{/if}
