<script lang="ts">
	import { formatDuration } from '@party-player/shared';
	import type { WaveformMixMarkers } from '../types';

	type Props = {
		peaks?: number[];
		/** Playback progress as a fraction (`0..1`). */
		progress?: number;
		label: string;
		valueText?: string;
		interactive?: boolean;
		onSeek?: (fraction: number) => void;
		maxBars?: number;
		class?: string;
		disabled?: boolean;
		loading?: boolean;
		title?: string;
		size?: 'sm' | 'md' | 'lg';
		onUnavailable?: () => void;
		mixMarkers?: WaveformMixMarkers | null;
		durationSecs?: number | null;
	};

	let {
		peaks = [],
		progress = 0,
		label,
		valueText,
		interactive = false,
		onSeek,
		maxBars = 96,
		class: className = '',
		disabled = false,
		loading = false,
		title = undefined,
		size = 'md',
		onUnavailable,
		mixMarkers = null,
		durationSecs = null
	}: Props = $props();

	let containerEl: HTMLElement | undefined = $state();
	let dragRatio: number | null = $state(null);
	let dragging = false;
	let activePointerId: number | null = null;
	let suppressClick = false;
	let suppressClickTimer: ReturnType<typeof setTimeout> | undefined;
	const uid = $props.id();
	const gradientId = `wave-gradient-${uid}`;

	const safeProgress = $derived(Number.isFinite(progress) ? Math.min(1, Math.max(0, progress)) : 0);
	const bars = $derived.by(() => {
		const source = Array.isArray(peaks) ? peaks : [];
		const valid = source.map((value) =>
			Number.isFinite(value) ? Math.min(1, Math.max(0, value)) : 0
		);
		if (valid.length === 0 || !valid.some((value) => value > 0)) return [];
		const count = Math.max(1, Math.min(Math.max(1, maxBars), valid.length));
		const sampled: number[] = [];
		for (let index = 0; index < count; index += 1) {
			const sourceIndex = Math.min(valid.length - 1, Math.floor((index / count) * valid.length));
			sampled.push(valid[sourceIndex] ?? 0);
		}
		return sampled.map((peak) => Math.max(8, Math.min(96, peak * 96)));
	});
	const displayPct = $derived.by(() => {
		const ratio = dragRatio ?? safeProgress;
		return Math.min(100, Math.max(0, Number.isFinite(ratio) ? ratio * 100 : 0));
	});
	const resolvedValueText = $derived(
		valueText ??
			(durationSecs && durationSecs > 0
				? `${formatDuration((displayPct / 100) * durationSecs)} of ${formatDuration(durationSecs)}`
				: undefined)
	);
	const heightClass = $derived(size === 'lg' ? 'h-12 sm:h-16' : size === 'sm' ? 'h-7' : 'h-12');
	const showLinearFallback = $derived(bars.length === 0);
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
		const isOverlapStyle =
			overlapSecs > 0.05 ||
			/crossfade|blend|echo|bass_swap|filter_sweep|downbeat_cut/i.test(markers.style);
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
		onSeek?.(Math.min(1, Math.max(0, ratio)));
	}

	function beginDrag(event: PointerEvent) {
		if (!interactive || disabled) return;
		if (event.pointerType === 'mouse' && event.button !== 0) return;
		if (dragging && activePointerId != null) return;
		clearSuppressClick();
		dragging = true;
		activePointerId = event.pointerId;
		dragRatio = ratioFromEvent(event);
		if (containerEl && typeof containerEl.setPointerCapture === 'function') {
			try {
				containerEl.setPointerCapture(event.pointerId);
			} catch {
				// Pointer capture is best-effort.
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
		if (!allowSeek || disabled) return;
		if (onSeek) {
			onSeek(ratio);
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
		if (!onSeek) return;
		const current = safeProgress;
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
		const element = containerEl;
		if (!element) return;
		element.style.setProperty('--pp-wave-progress', `${displayPct}%`);
		if (mixWindow) {
			element.style.setProperty('--pp-mix-start', `${mixWindow.startPct}%`);
			element.style.setProperty(
				'--pp-mix-width',
				`${Math.max(0, mixWindow.endPct - mixWindow.startPct)}%`
			);
			element.style.setProperty('--pp-mix-end', `${mixWindow.endPct}%`);
			element.style.setProperty('--pp-mix-incoming', `${mixWindow.incomingPct}%`);
		} else {
			element.style.removeProperty('--pp-mix-start');
			element.style.removeProperty('--pp-mix-width');
			element.style.removeProperty('--pp-mix-end');
			element.style.removeProperty('--pp-mix-incoming');
		}
	});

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
		focusable="false"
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
			<div class="pp-mix-zone absolute inset-y-0 {mixZoneClass}">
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
				class="pp-mix-start absolute inset-y-0 w-[2px] -translate-x-1/2 rounded-full {mixEdgeClass}"
			></div>
			<div
				class="pp-mix-end absolute inset-y-0 w-[2px] -translate-x-1/2 rounded-full {mixEdgeClass}"
			></div>
			{#if mixWindow.showIncoming}
				<div
					class="pp-mix-incoming absolute inset-y-0 border-l border-dashed {mixIncomingClass}"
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
					class="pp-wave-fill bg-accent-gradient h-full rounded-full transition-[width] duration-150"
				></div>
			</div>
			{#if interactive}
				<span
					class="pp-wave-knob pointer-events-none absolute top-1/2 -translate-x-1/2 -translate-y-1/2 rounded-full border border-white/70 bg-white shadow-[0_0_12px_rgba(255,255,255,0.5)] {knobClass}"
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
		<div class="pp-wave-progress-overlay pointer-events-none absolute inset-0">
			{@render waveLayers(true)}
		</div>
		{#if interactive}
			<span
				class="pp-wave-cursor pointer-events-none absolute inset-y-0.5 w-[2px] rounded-full bg-white/85 shadow-[0_0_8px_rgba(255,255,255,0.55)]"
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
			: 'cursor-pointer'} {className}"
		role="slider"
		aria-label={label}
		aria-orientation="horizontal"
		aria-valuemin={0}
		aria-valuemax={100}
		aria-valuenow={Math.round(displayPct)}
		aria-valuetext={resolvedValueText}
		aria-disabled={disabled}
		aria-busy={loading && showLinearFallback}
		{title}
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
		bind:this={containerEl}
		class="relative w-full overflow-hidden rounded-xl select-none {heightClass} {className}"
		role="progressbar"
		aria-label={label}
		aria-valuemin={0}
		aria-valuemax={100}
		aria-valuenow={Math.round(displayPct)}
		aria-valuetext={resolvedValueText}
		aria-busy={loading && showLinearFallback}
		{title}
	>
		{@render content()}
	</div>
{/if}

<style>
	.pp-wave-fill {
		width: var(--pp-wave-progress, 0%);
	}

	.pp-wave-knob,
	.pp-wave-cursor {
		left: var(--pp-wave-progress, 0%);
	}

	.pp-wave-progress-overlay {
		clip-path: inset(0 calc(100% - var(--pp-wave-progress, 0%)) 0 0);
	}

	.pp-mix-zone {
		left: var(--pp-mix-start, 0%);
		width: var(--pp-mix-width, 0%);
	}

	.pp-mix-start {
		left: var(--pp-mix-start, 0%);
	}

	.pp-mix-end {
		left: var(--pp-mix-end, 0%);
	}

	.pp-mix-incoming {
		left: var(--pp-mix-incoming, 0%);
	}
</style>
