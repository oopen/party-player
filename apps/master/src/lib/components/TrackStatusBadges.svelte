<script lang="ts">
	import type { TrackInsight, TransitionInsight } from '../api';

	interface Props {
		insight?: TrackInsight | null;
		showMetrics?: boolean;
		showTransition?: boolean;
		compact?: boolean;
		class?: string;
		onRetryAnalysis?: () => void;
		retrying?: boolean;
	}

	let {
		insight = null,
		showMetrics = false,
		showTransition = false,
		compact = false,
		class: className = '',
		onRetryAnalysis,
		retrying = false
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

	function stageLabel(stage: string): string {
		switch (stage) {
			case 'decoding':
				return 'decoding';
			case 'dsp':
				return 'DSP';
			case 'rhythm':
				return 'rhythm';
			case 'style':
				return 'style';
			case 'metadata':
				return 'metadata';
			case 'done':
				return 'done';
			default:
				return stage.replaceAll('_', ' ');
		}
	}

	function analysisPercent(insight: TrackInsight): number | null {
		const progress = insight.analysis_progress;
		if (progress == null || !Number.isFinite(progress)) return null;
		return Math.round(Math.min(1, Math.max(0, progress)) * 100);
	}

	function analysisLabel(insight: TrackInsight): string {
		if (insight.analysis_state === 'analyzing') {
			const stage = insight.analysis_stage?.trim().toLowerCase() ?? '';
			const pct = analysisPercent(insight);
			if (stage) {
				const enriching = stage === 'style' || stage === 'metadata';
				return `${enriching ? 'Enriching…' : 'Analyzing…'} ${stageLabel(stage)}${pct != null ? ` ${pct}%` : ''}`;
			}
			return pct != null ? `Analyzing… ${pct}%` : 'Analyzing…';
		}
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

	function analysisTitle(insight: TrackInsight): string {
		if (insight.error) {
			return insight.analysis_stage
				? `${stageLabel(insight.analysis_stage)} · ${insight.error}`
				: insight.error;
		}
		if (insight.analysis_state === 'analyzing') {
			const bits: string[] = [];
			if (insight.analysis_stage) bits.push(`Stage: ${stageLabel(insight.analysis_stage)}`);
			const pct = analysisPercent(insight);
			if (pct != null) bits.push(`${pct}%`);
			if (bits.length > 0) return bits.join(' · ');
		}
		return analysisLabel(insight);
	}

	function percentLabel(value: number | null | undefined): string | null {
		if (value == null || !Number.isFinite(value)) return null;
		return `${Math.round(Math.min(1, Math.max(0, value)) * 100)}%`;
	}

	function dbfsLabel(value: number | null | undefined): string | null {
		if (value == null || !Number.isFinite(value)) return null;
		return `${value.toFixed(1)} dBFS`;
	}

	function keyLabel(insight: TrackInsight): string | null {
		const bits = [insight.musical_key, insight.key_camelot]
			.filter((value): value is string => Boolean(value && value.trim()))
			.map((value) => value.trim());
		return bits.length > 0 ? bits.join(' · ') : null;
	}

	function sourceTitle(insight: TrackInsight): string {
		const bits: string[] = [];
		if (insight.bpm) {
			bits.push(
				`${Math.round(insight.bpm)} BPM${insight.bpm_confidence != null ? ` (${Math.round(insight.bpm_confidence * 100)}% conf.)` : ''}`
			);
		}
		if (insight.musical_key || insight.key_camelot) {
			bits.push(
				`key ${[insight.musical_key, insight.key_camelot].filter(Boolean).join(' / ')}`
			);
		}
		const intro = percentLabel(insight.intro_energy);
		if (intro) bits.push(`intro energy ${intro}`);
		const outro = percentLabel(insight.outro_energy);
		if (outro) bits.push(`outro energy ${outro}`);
		const vocal = percentLabel(insight.vocal_score);
		if (vocal) bits.push(`vocal ${vocal}`);
		const rms = dbfsLabel(insight.rms_dbfs);
		if (rms) bits.push(`RMS ${rms}`);
		const peak = dbfsLabel(insight.peak_dbfs);
		if (peak) bits.push(`peak ${peak}`);
		if (insight.style_tags.length > 0) bits.push(insight.style_tags.join(', '));
		if (insight.confidence > 0) bits.push(`confidence ${Math.round(insight.confidence * 100)}%`);
		if (insight.cache_bytes) {
			bits.push(`cache ${(insight.cache_bytes / 1_048_576).toFixed(1)} MB`);
		}
		return bits.join(' · ');
	}

	function styleLabel(style: string): string {
		switch (style) {
			case 'fade_out_in':
				return 'Fade out/in';
			case 'beat_aligned_fade':
				return 'Beat-aligned fade';
			case 'crossfade_bar_aligned':
				return 'Crossfade';
			case 'bass_swap_crossfade':
				return 'Bass-swap crossfade';
			case 'filter_sweep_crossfade':
				return 'Filter fade';
			case 'downbeat_cut':
				return 'Downbeat cut';
			case 'long_blend':
				return 'Long blend';
			case 'echo_out':
				return 'Echo out';
			default:
				return 'Fade out/in';
		}
	}

	function transitionLabel(transition: TransitionInsight): string {
		if (transition.failed) return 'Mix unavailable · fallback fade';
		if (!transition.ready) return transition.override ? 'Manual mix pending' : 'Mix pending';
		const prefix = transition.override ? 'Manual mix' : 'Mix';
		const style = styleLabel(transition.style);
		const overlap =
			transition.overlap_secs > 0 ? ` ${transition.overlap_secs.toFixed(1)}s` : '';
		if (!transition.attached) return `${prefix} planned · ${style}${overlap}`;
		return `${prefix} ready · ${style}${overlap}`;
	}

	function transitionTone(transition: TransitionInsight): string {
		if (transition.failed) return 'border-rose-400/20 bg-rose-500/[0.08] text-rose-100/80';
		if (!transition.ready) return 'border-white/[0.08] bg-white/[0.04] text-white/45';
		if (transition.override) return 'border-amber-300/25 bg-amber-400/10 text-amber-100';
		if (transition.attached) return 'border-fuchsia-300/20 bg-fuchsia-500/10 text-fuchsia-100';
		return 'border-white/[0.08] bg-white/[0.04] text-white/50';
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
	<div
		class="flex flex-wrap items-center gap-1 {className}"
		title={sourceTitle(insight) || insight.title}
	>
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
			title={analysisTitle(insight)}
		>
			{#if insight.analysis_state === 'analyzing'}
				<span class="h-1.5 w-1.5 animate-pulse rounded-full bg-current"></span>
			{/if}
			{analysisLabel(insight)}
		</span>
		{#if (insight.analysis_state === 'failed' || insight.error) && onRetryAnalysis}
			<button
				type="button"
				class="inline-flex items-center rounded-full border border-rose-300/25 bg-rose-500/10 px-1.5 py-0.5 font-semibold text-rose-100 transition hover:border-rose-300/45 hover:bg-rose-500/20 focus-visible:ring-2 focus-visible:ring-rose-300 focus-visible:outline-none disabled:opacity-50 {compact
					? 'text-[9.5px]'
					: 'text-[11px]'}"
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
			{#if keyLabel(insight)}
				<span
					class="inline-flex items-center rounded-full border border-teal-300/20 bg-teal-500/10 px-1.5 py-0.5 font-mono font-semibold text-teal-100 {compact
						? 'text-[9.5px]'
						: 'text-[11px]'}"
					title={[
						insight.musical_key ? `Key ${insight.musical_key}` : null,
						insight.key_camelot ? `Camelot ${insight.key_camelot}` : null
					]
						.filter(Boolean)
						.join(' · ')}
				>
					{keyLabel(insight)}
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
				class="inline-flex items-center gap-1 rounded-full border px-1.5 py-0.5 font-semibold whitespace-nowrap {transitionTone(
					insight.transition
				)} {compact ? 'text-[9.5px]' : 'text-[11px]'}"
				title={insight.transition.reasons.join(' · ')}
			>
				{transitionLabel(insight.transition)}
			</span>
		{/if}
	</div>
{/if}
