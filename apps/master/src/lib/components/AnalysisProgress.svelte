<script lang="ts">
	import { Check, Clock3, LoaderCircle, TriangleExclamationPoint } from '@lucide/svelte';
	import type { TrackInsight } from '../api';

	interface Props {
		insight?: TrackInsight | null;
		class?: string;
		onRetryAnalysis?: () => void;
		retrying?: boolean;
	}

	let {
		insight = null,
		class: className = '',
		onRetryAnalysis,
		retrying = false
	}: Props = $props();

	const STEPS = [
		{ key: 'waveform', label: 'Waveform' },
		{ key: 'bpm', label: 'BPM' },
		{ key: 'style', label: 'Style' },
		{ key: 'details', label: 'Details' },
		{ key: 'done', label: 'Done' }
	] as const;

	type StepState = 'done' | 'active' | 'failed' | 'pending';

	function stageIndex(stage: string | null | undefined): number {
		switch ((stage ?? '').trim().toLowerCase()) {
			case 'decoding':
			case 'dsp':
				return 0;
			case 'rhythm':
				return 1;
			case 'style':
				return 2;
			case 'metadata':
				return 3;
			case 'done':
				return 4;
			default:
				return -1;
		}
	}

	function clampPercent(value: number | null | undefined, fallback: number): number {
		if (value == null || !Number.isFinite(value)) return fallback;
		return Math.round(Math.min(1, Math.max(0, value)) * 100);
	}

	const view = $derived.by(() => {
		if (!insight) {
			return {
				percent: 0,
				label: 'Preparing analysis…',
				tone: 'text-white/45',
				bar: 'bg-white/20',
				currentIndex: -1,
				completed: false,
				failed: false,
				busy: false,
				fetching: false,
				title: 'Waiting for track insights'
			};
		}
		const state = insight.analysis_state;
		const index = stageIndex(insight.analysis_stage);
		if (state === 'done') {
			return {
				percent: 100,
				label: 'Analysis complete',
				tone: 'text-emerald-200',
				bar: 'bg-emerald-400',
				currentIndex: STEPS.length - 1,
				completed: true,
				failed: false,
				busy: false,
				fetching: false,
				title: insight.analysis_source
					? `Analysis complete · ${insight.analysis_source}`
					: 'Analysis complete'
			};
		}
		if (state === 'failed') {
			return {
				percent: 100,
				label: insight.error?.trim() || 'Analysis failed',
				tone: 'text-rose-200',
				bar: 'bg-rose-400',
				currentIndex: index,
				completed: false,
				failed: true,
				busy: false,
				fetching: false,
				title: insight.error || 'Analysis failed'
			};
		}
		if (state === 'analyzing') {
			const stage = (insight.analysis_stage ?? '').trim().toLowerCase();
			let label = 'Analyzing…';
			switch (stage) {
				case 'decoding':
				case 'dsp':
					label = 'Waveform analysis';
					break;
				case 'rhythm':
					label = 'BPM detection';
					break;
				case 'style':
					label = 'Style detection';
					break;
				case 'metadata':
					label = 'Metadata enrichment';
					break;
				case 'done':
					label = 'Finishing analysis';
					break;
				default:
					label = 'Analyzing audio';
			}
			const percent = clampPercent(insight.analysis_progress, 5);
			return {
				percent,
				label,
				tone: 'text-fuchsia-200',
				bar: 'bg-accent-gradient',
				currentIndex: index >= 0 ? index : 0,
				completed: false,
				failed: false,
				busy: true,
				fetching: false,
				title: `${label} · ${percent}%`
			};
		}
		if (insight.cache_state === 'prefetching') {
			const percent = clampPercent(insight.prefetch_progress, 5);
			return {
				percent,
				label: 'Fetching audio',
				tone: 'text-amber-200',
				bar: 'bg-amber-400',
				currentIndex: -1,
				completed: false,
				failed: false,
				busy: true,
				fetching: true,
				title: insight.prefetch_progress != null ? `Fetching audio · ${percent}%` : 'Fetching audio'
			};
		}
		if (insight.cache_state === 'cached') {
			return {
				percent: 0,
				label: 'Queued for analysis',
				tone: 'text-white/55',
				bar: 'bg-white/25',
				currentIndex: -1,
				completed: false,
				failed: false,
				busy: false,
				fetching: false,
				title: 'Audio cached; waiting for an analysis worker'
			};
		}
		return {
			percent: 0,
			label: 'Waiting for audio',
			tone: 'text-white/45',
			bar: 'bg-white/20',
			currentIndex: -1,
			completed: false,
			failed: false,
			busy: false,
			fetching: false,
			title: insight.error || 'Waiting for audio before analysis can start'
		};
	});

	function stepState(index: number): StepState {
		if (view.completed) return 'done';
		if (view.failed) {
			if (view.currentIndex < 0) return 'pending';
			if (index < view.currentIndex) return 'done';
			return index === view.currentIndex ? 'failed' : 'pending';
		}
		if (view.currentIndex < 0) return 'pending';
		if (index < view.currentIndex) return 'done';
		return index === view.currentIndex ? 'active' : 'pending';
	}

	function stepClass(state: StepState): string {
		switch (state) {
			case 'done':
				return 'text-emerald-200/80';
			case 'active':
				return 'text-fuchsia-200';
			case 'failed':
				return 'text-rose-200';
			default:
				return 'text-white/30';
		}
	}

	const barWidth = $derived(
		view.completed || view.failed ? 100 : Math.max(view.percent, view.busy ? 6 : 3)
	);
</script>

{#if insight}
	{#if view.completed}
		<div
			class="inline-flex max-w-full min-w-0 items-center gap-1.5 text-[10.5px] font-semibold text-emerald-200/80 {className}"
			title={view.title}
		>
			<Check class="h-3 w-3 shrink-0" />
			<span class="truncate">Analyzed</span>
		</div>
	{:else}
		<div class="rounded-xl border border-white/[0.06] bg-black/15 px-2.5 py-2 {className}">
			<div class="flex items-center justify-between gap-2">
				<span
					class="inline-flex min-w-0 items-center gap-1.5 text-[10.5px] font-semibold {view.tone}"
					title={view.title}
				>
					{#if view.failed}
						<TriangleExclamationPoint class="h-3 w-3 shrink-0" />
					{:else if view.busy}
						<LoaderCircle class="h-3 w-3 shrink-0 animate-spin" />
					{:else}
						<Clock3 class="h-3 w-3 shrink-0" />
					{/if}
					<span class="truncate">{view.label}</span>
				</span>
				<div class="flex shrink-0 items-center gap-1.5">
					{#if view.failed && onRetryAnalysis}
						<button
							type="button"
							class="inline-flex h-5 items-center rounded-full border border-rose-300/25 bg-rose-500/10 px-1.5 text-[9.5px] font-semibold text-rose-100 transition hover:border-rose-300/45 hover:bg-rose-500/20 focus-visible:ring-2 focus-visible:ring-rose-300 focus-visible:outline-none disabled:opacity-50"
							onclick={(event) => {
								event.stopPropagation();
								onRetryAnalysis?.();
							}}
							disabled={retrying}
							title="Retry track analysis"
						>
							{retrying ? 'Retrying…' : 'Retry'}
						</button>
					{/if}
					<span class="font-mono text-[10px] text-white/45 tabular-nums">{view.percent}%</span>
				</div>
			</div>
			<div
				class="mt-1.5 h-1.5 overflow-hidden rounded-full bg-white/[0.08]"
				role="progressbar"
				aria-label="Analysis progress"
				aria-valuemin="0"
				aria-valuemax="100"
				aria-valuenow={view.percent}
				title={view.title}
			>
				<div
					class="h-full rounded-full transition-[width] duration-300 {view.bar}"
					style="width: {barWidth}%"
				></div>
			</div>
			<div class="mt-1.5 flex flex-wrap items-center gap-x-2 gap-y-1 text-[9.5px] font-semibold">
				{#each STEPS as step, index (step.key)}
					{const state = $derived(stepState(index))}
					<span class="inline-flex items-center gap-1 {stepClass(state)}">
						{#if state === 'done'}
							<Check class="h-2.5 w-2.5 shrink-0" />
						{:else if state === 'active'}
							<span class="h-1.5 w-1.5 shrink-0 animate-pulse rounded-full bg-current"></span>
						{:else if state === 'failed'}
							<TriangleExclamationPoint class="h-2.5 w-2.5 shrink-0" />
						{:else}
							<span class="h-1.5 w-1.5 shrink-0 rounded-full border border-current"></span>
						{/if}
						<span>{step.label}</span>
					</span>
				{/each}
			</div>
		</div>
	{/if}
{/if}
