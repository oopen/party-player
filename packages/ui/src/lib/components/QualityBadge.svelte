<script lang="ts">
	import { LoaderCircle } from '@lucide/svelte';
	import {
		qualityColorClass,
		qualityLabel,
		qualityLevel,
		type QualityInfoLike,
		type QualityLevel
	} from '@party-player/shared';
	import { useI18n } from '../i18n/svelte.svelte';
	import { cn } from '../utils';

	type Props = {
		quality?: QualityInfoLike | null;
		label?: string;
		loading?: boolean;
		unavailable?: boolean;
		showUnavailable?: boolean;
		compact?: boolean;
		class?: string;
	};

	let {
		quality = null,
		label,
		loading = false,
		unavailable = false,
		showUnavailable = true,
		compact = false,
		class: className = ''
	}: Props = $props();

	const i18n = useI18n();

	const LEVEL_LABEL_KEYS: Record<QualityLevel, string> = {
		red: 'quality.levelRed',
		orange: 'quality.levelOrange',
		yellow: 'quality.levelYellow',
		green: 'quality.levelGreen',
		unknown: 'quality.levelUnknown'
	};

	const LEVEL_DESC_KEYS: Record<QualityLevel, string> = {
		red: 'quality.descRed',
		orange: 'quality.descOrange',
		yellow: 'quality.descYellow',
		green: 'quality.descGreen',
		unknown: 'quality.descUnknown'
	};

	function inferFallbackQuality(text: string): QualityInfoLike | null {
		const lower = text.toLowerCase();
		if (!lower.trim()) return null;
		if (/\b(lossless|flac|alac|wav|wave|aiff|aif|pcm)\b/.test(lower)) {
			return { tier: 'lossless' };
		}
		const bitrateMatch = lower.match(/\b(\d{1,5})\s*kbps\b/);
		const codecMatch = lower.match(/\b(opus|vorbis|aac|mp3)\b/);
		if (bitrateMatch || codecMatch) {
			return {
				codec: codecMatch?.[1] ?? null,
				bitrate_kbps: bitrateMatch ? Number(bitrateMatch[1]) : null
			};
		}
		if (/\bhigh quality\b/.test(lower)) return { tier: 'high' };
		if (/\bmedium quality\b/.test(lower)) return { tier: 'medium' };
		if (/\blow quality\b/.test(lower)) return { tier: 'low' };
		return null;
	}

	const resolvedLabel = $derived(qualityLabel(quality) || label?.trim() || '');
	const fallbackQuality = $derived(quality ? null : inferFallbackQuality(label?.trim() ?? ''));
	const level = $derived<QualityLevel>(
		quality ? qualityLevel(quality) : fallbackQuality ? qualityLevel(fallbackQuality) : 'unknown'
	);
	const levelClass = $derived(qualityColorClass(level));
	const levelLabel = $derived(i18n.t(LEVEL_LABEL_KEYS[level]));
	const levelDescription = $derived(i18n.t(LEVEL_DESC_KEYS[level]));
	const ariaLabel = $derived(i18n.t('quality.aria', { label: resolvedLabel }));
	const titleText = $derived(
		i18n.t('quality.titleDetail', {
			label: resolvedLabel,
			level: levelLabel,
			description: levelDescription
		})
	);
	const sizeClass = $derived(
		compact ? 'gap-1 px-1.5 py-0.5 text-[9px]' : 'gap-1.5 px-2 py-0.5 text-[10px]'
	);
	const mutedUnavailable = $derived(qualityColorClass('unknown'));
</script>

{#if resolvedLabel}
	<span
		class={cn(
			'inline-flex max-w-full shrink-0 items-center rounded-full border font-semibold tracking-wide',
			levelClass,
			sizeClass,
			className
		)}
		data-quality-level={level}
		title={titleText}
		aria-label={ariaLabel}
	>
		<span class="h-1.5 w-1.5 shrink-0 rounded-full bg-current" aria-hidden="true"></span>
		<span class="truncate">{resolvedLabel}</span>
	</span>
{:else if loading}
	<span
		class={cn(
			'inline-flex shrink-0 items-center rounded-full border border-white/[0.08] bg-white/[0.04] font-medium text-white/45',
			sizeClass,
			className
		)}
		role={compact ? undefined : 'status'}
		aria-label={i18n.t('quality.loadingAria')}
		title={i18n.t('quality.loadingAria')}
		aria-busy="true"
		data-quality-level="unknown"
	>
		<LoaderCircle class="h-2.5 w-2.5 animate-spin motion-reduce:animate-none" aria-hidden="true" />
		{#if !compact}
			<span>{i18n.t('quality.loading')}</span>
		{/if}
	</span>
{:else if unavailable && showUnavailable}
	<span
		class={cn(
			'inline-flex shrink-0 items-center gap-1 rounded-full border font-medium',
			mutedUnavailable,
			sizeClass,
			className
		)}
		title={i18n.t('quality.unavailable')}
		aria-label={i18n.t('quality.unavailable')}
		data-quality-level="unknown"
	>
		<span class="h-1.5 w-1.5 shrink-0 rounded-full bg-current" aria-hidden="true"></span>
		<span>{i18n.t('quality.unavailable')}</span>
	</span>
{/if}
