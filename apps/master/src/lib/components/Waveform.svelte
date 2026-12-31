<script lang="ts">
	import { WaveformProgress, type WaveformMixMarkers } from '@party-player/ui';

	interface Props {
		peaks?: number[];
		/** Percentage progress (`0..100`) used by the Master console. */
		progress: number;
		interactive?: boolean;
		disabled?: boolean;
		loading?: boolean;
		label?: string;
		title?: string;
		size?: 'sm' | 'md' | 'lg';
		onseek?: (ratio: number) => void;
		onUnavailable?: () => void;
		mixMarkers?: WaveformMixMarkers | null;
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

	const fraction = $derived(
		Number.isFinite(progress) ? Math.min(1, Math.max(0, progress / 100)) : 0
	);
</script>

<WaveformProgress
	{peaks}
	progress={fraction}
	{label}
	{interactive}
	{disabled}
	{loading}
	{title}
	{size}
	onSeek={onseek}
	{onUnavailable}
	{mixMarkers}
	{durationSecs}
	maxBars={160}
/>
