<script lang="ts">
	import type { TrackInsight, TransitionInsight } from '../api';

	interface Props {
		insight?: TrackInsight | null;
		showMetrics?: boolean;
		showTransition?: boolean;
		compact?: boolean;
		class?: string;
	}

	let {
		insight = null,
		showMetrics = false,
		showTransition = false,
		compact = false,
		class: className = ''
	}: Props = $props();

	function cacheLabel(insight: TrackInsight): string {
		switch (insight.cache_state) {
			case 'cached':
				return 'Cached';
			case 'prefetching': {
				const pct =
					insight.prefetch_progress != null
						? ` ${Math.round(Math.min(1, Math.max(0, insight.prefetch_progress)) * 100)}%`
						: insight.prefetch_bytes
							? ` ${(insight.prefetch_bytes / 1_048_576).toFixed(1)} MB`
							: '';
				return `Prefetch${pct}`;
			}
			case 'failed':
				return 'Cache failed';
			default:
				return 'Not cached';
		}
	}

	function analysisLabel(insight: TrackInsight): string {
		if (insight.analysis_state === 'analyzing') return 'Analyzing…';
		if (insight.analysis_state === 'failed') return 'Analysis failed';
		if (insight.analysis_state === 'pending') {
			return insight.cache_state === 'cached' ? 'Analysis queued' : 'Waiting for audio';
		}
		const source = insight.analysis_source.toLowerCase();
		if (source.includes('local') && source.includes('reccobeats')) return 'Local + Recco';
		if (source.includes('local')) return 'Local';
		if (source.includes('reccobeats')) return 'ReccoBeats';
		if (source.includes('dsp')) return 'DSP';
		return source ? source : 'Done';
	}

	function sourceTitle(insight: TrackInsight): string {
		const bits: string[] = [];
		if (insight.bpm) {
			bits.push(
				`${Math.round(insight.bpm)} BPM${insight.bpm_confidence != null ? ` (${Math.round(insight.bpm_confidence * 100)}% conf.)` : ''}`
			);
		}
		if (insight.style_tags.length > 0) bits.push(insight.style_tags.join(', '));
		if (insight.confidence > 0) bits.push(`confidence ${Math.round(insight.confidence * 100)}%`);
		if (insight.cache_bytes) {
			bits.push(`cache ${(insight.cache_bytes / 1_048_576).toFixed(1)} MB`);
		}
		return bits.join(' · ');
	}

	function styleLabel(style: string): string {
		switch (style) {
			case 'crossfade_bar_aligned':
				return 'Crossfade';
			case 'bass_swap_crossfade':
				return 'Bass-swap crossfade';
			case 'filter_sweep_crossfade':
				return 'Filter-sweep crossfade';
			case 'beat_aligned_fade':
				return 'Beat-aligned fade';
			case 'downbeat_cut':
				return 'Downbeat cut';
			default:
				return 'Fade out/in';
		}
	}

	function transitionLabel(transition: TransitionInsight): string {
		if (transition.failed) return 'Mix unavailable · fallback fade';
		if (!transition.attached) return `Mix planned · ${styleLabel(transition.style)}`;
		if (transition.style === 'crossfade_bar_aligned' || transition.style.startsWith('bass_swap') || transition.style.startsWith('filter_sweep')) {
			return `Mix · ${styleLabel(transition.style)} ${transition.overlap_secs.toFixed(1)}s`;
		}
		return `Mix · ${styleLabel(transition.style)}`;
	}

	const cacheTone = $derived(
		insight?.cache_state === 'cached'
			? 'border-emerald-400/20 bg-emerald-500/10 text-emerald-100'
			: insight?.cache_state === 'prefetching'
				? 'border-amber-300/20 bg-amber-400/10 text-amber-100'
				: insight?.cache_state === 'failed'
					? 'border-rose-400/25 bg-rose-500/10 text-rose-100'
					: 'border-white/[0.08] bg-white/[0.04] text-white/45'
	);
	const analysisTone = $derived(
		insight?.analysis_state === 'done'
			? 'border-sky-400/20 bg-sky-500/10 text-sky-100'
			: insight?.analysis_state === 'analyzing'
				? 'border-amber-300/20 bg-amber-400/10 text-amber-100'
				: insight?.analysis_state === 'failed'
					? 'border-rose-400/25 bg-rose-500/10 text-rose-100'
					: 'border-white/[0.08] bg-white/[0.04] text-white/45'
	);
</script>

{#if insight}
	<div class="flex flex-wrap items-center gap-1 {className}" title={sourceTitle(insight) || insight.title}>
		<span
			class="inline-flex items-center gap-1 rounded-full border px-1.5 py-0.5 font-semibold whitespace-nowrap {cacheTone} {compact
				? 'text-[9.5px]'
				: 'text-[11px]'}"
		>
			<span
				class="h-1.5 w-1.5 rounded-full bg-current {insight.cache_state === 'prefetching'
					? 'animate-pulse'
					: ''}"
			></span>
			{cacheLabel(insight)}
		</span>
		<span
			class="inline-flex items-center gap-1 rounded-full border px-1.5 py-0.5 font-semibold whitespace-nowrap {analysisTone} {compact
				? 'text-[9.5px]'
				: 'text-[11px]'}"
			title={insight.error ?? analysisLabel(insight)}
		>
			{#if insight.analysis_state === 'analyzing'}
				<span class="h-1.5 w-1.5 animate-pulse rounded-full bg-current"></span>
			{/if}
			{analysisLabel(insight)}
		</span>
		{#if insight.error}
			<span
				class="inline-flex max-w-[180px] items-center truncate rounded-full border border-rose-400/20 bg-rose-500/[0.08] px-1.5 py-0.5 text-[9.5px] text-rose-100/80"
				title={insight.error}
			>
				{insight.error}
			</span>
		{/if}
		{#if showMetrics}
			{#if insight.bpm}
				<span
					class="inline-flex items-center rounded-full border border-violet-300/20 bg-violet-500/10 px-1.5 py-0.5 font-mono font-semibold text-violet-100 {compact
						? 'text-[9.5px]'
						: 'text-[11px]'}"
				>
					{Math.round(insight.bpm)} BPM
				</span>
			{/if}
			{#each insight.style_tags.slice(0, 2) as tag (tag)}
				<span
					class="inline-flex max-w-[120px] items-center truncate rounded-full border border-sky-300/15 bg-sky-500/[0.08] px-1.5 py-0.5 font-semibold text-sky-100 {compact
						? 'text-[9.5px]'
						: 'text-[11px]'}"
				>
					{tag}
				</span>
			{/each}
		{/if}
		{#if showTransition && insight.transition}
			<span
				class="inline-flex items-center gap-1 rounded-full border px-1.5 py-0.5 font-semibold whitespace-nowrap {insight.transition.failed
					? 'border-rose-400/20 bg-rose-500/[0.08] text-rose-100/80'
					: insight.transition.attached
						? 'border-fuchsia-300/20 bg-fuchsia-500/10 text-fuchsia-100'
						: 'border-white/[0.08] bg-white/[0.04] text-white/50'} {compact
					? 'text-[9.5px]'
					: 'text-[11px]'}"
				title={insight.transition.reasons.join(' · ')}
			>
				{transitionLabel(insight.transition)}
			</span>
		{/if}
	</div>
{/if}
