import { clamp01, cleanText } from '../text';
import { formatNumber, formatRelativeTime as intlRelativeTime, formatTime } from '../i18n';

export {
	artworkGradient,
	artworkGradientIndex,
	avatarGradient,
	avatarGradientIndex,
	clamp,
	clamp01,
	initials,
	seedIndex,
	truncate
} from '../text';

export interface DurationOptions {
	/** Text returned for missing, negative or non-finite durations. */
	fallback?: string;
	/** Always render `h:mm:ss` even below one hour. */
	forceHours?: boolean;
}

/** Formats seconds as `m:ss` (or `h:mm:ss` for durations of at least one hour). */
export function formatDuration(
	seconds: number | null | undefined,
	options: DurationOptions = {}
): string {
	const fallback = options.fallback ?? '';
	if (typeof seconds !== 'number' || !Number.isFinite(seconds) || seconds < 0) return fallback;
	const total = Math.floor(seconds);
	const hours = Math.floor(total / 3600);
	const minutes = Math.floor((total % 3600) / 60);
	const secs = total % 60;
	if (hours > 0 || options.forceHours) {
		return `${hours}:${String(minutes).padStart(2, '0')}:${String(secs).padStart(2, '0')}`;
	}
	return `${minutes}:${String(secs).padStart(2, '0')}`;
}

/** Formats a local wall-clock time (used by the TV screen clock HUD). */
export function formatClockTime(
	value: Date | number = new Date(),
	locale = 'en',
	options: Intl.DateTimeFormatOptions = { hour: '2-digit', minute: '2-digit' }
): string {
	return formatTime(value, options, locale);
}

/** Formats an absolute timestamp relative to now. */
export function formatRelativeTime(
	value: Date | number,
	now: number = Date.now(),
	locale = 'en'
): string {
	return intlRelativeTime(value, now, locale);
}

/** Formats presence elapsed seconds ("Seen 5s ago", "Offline" when unknown). */
export function formatLastSeen(
	lastSeenSecs: number | null | undefined,
	labels: {
		offline?: string;
		justNow?: string;
		seconds?: (seconds: number) => string;
		minutes?: (minutes: number) => string;
		hours?: (hours: number) => string;
	} = {}
): string {
	if (typeof lastSeenSecs !== 'number' || !Number.isFinite(lastSeenSecs)) {
		return labels.offline ?? 'Offline';
	}
	const value = Math.max(0, Math.round(lastSeenSecs));
	if (value < 5) return labels.justNow ?? 'Seen just now';
	if (value < 60) {
		return labels.seconds ? labels.seconds(value) : `Seen ${value}s ago`;
	}
	const minutes = Math.floor(value / 60);
	if (minutes < 60) {
		return labels.minutes ? labels.minutes(minutes) : `Seen ${minutes}m ago`;
	}
	const hours = Math.floor(minutes / 60);
	return labels.hours ? labels.hours(hours) : `Seen ${hours}h ago`;
}

/** Formats a byte count with binary units (KB/MB/GB/TB). */
export function formatBytes(bytes: number | null | undefined, fallback = '—'): string {
	if (bytes == null || !Number.isFinite(bytes) || bytes < 0) return fallback;
	if (bytes === 0) return '0 B';
	if (bytes >= 1_099_511_627_776) return `${(bytes / 1_099_511_627_776).toFixed(1)} TB`;
	if (bytes >= 1_073_741_824) return `${(bytes / 1_073_741_824).toFixed(1)} GB`;
	if (bytes >= 1_048_576) return `${(bytes / 1_048_576).toFixed(1)} MB`;
	if (bytes >= 1024) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
	return `${Math.round(bytes)} B`;
}

/** Human-readable provider label, matching Master and Guest surfaces. */
export function providerLabel(provider: string | null | undefined): string {
	const key = cleanText(provider ?? '').toLowerCase();
	if (key === 'soundcloud') return 'SoundCloud';
	if (key === 'youtube') return 'YouTube';
	if (key === 'local') return 'Local';
	return key || 'media';
}

/** Normalizes a provider key, inferring SoundCloud ids from numeric source ids. */
export function normalizeProvider(
	provider: unknown,
	sourceId?: unknown
): 'youtube' | 'soundcloud' | 'local' | string {
	const key = cleanText(provider).toLowerCase();
	if (key) return key;
	const id = cleanText(sourceId);
	return /^\d+$/.test(id) ? 'soundcloud' : 'youtube';
}

const PROVIDER_TOKEN_LABELS: Record<string, string> = {
	opus: 'Opus',
	aac: 'AAC',
	mp3: 'MP3',
	flac: 'FLAC',
	vorbis: 'Vorbis',
	wav: 'WAV',
	alac: 'ALAC',
	pcm: 'PCM',
	m4a: 'M4A',
	webm: 'WebM',
	ogg: 'Ogg',
	oga: 'Oga',
	mp4: 'MP4',
	hls: 'HLS',
	dash: 'DASH',
	progressive: 'Progressive'
};

export function prettyAudioToken(value: string): string {
	const cleaned = cleanText(value);
	if (!cleaned) return '';
	return PROVIDER_TOKEN_LABELS[cleaned.toLowerCase()] ?? cleaned;
}

export function formatPercent(value: number, fractionDigits = 0): string {
	return `${formatNumber(clamp01(value) * 100, {
		minimumFractionDigits: fractionDigits,
		maximumFractionDigits: fractionDigits
	})}%`;
}

export function safePercent(value: number): number {
	return Math.round(clamp01(value) * 100);
}

export { cleanArtist, cleanText, normalizeArtistFilter, safeSameOriginPath } from '../text';

/** Keeps non-finite values from leaking into CSS or ARIA attributes. */
export function finiteOr(value: unknown, fallback = 0): number {
	return typeof value === 'number' && Number.isFinite(value) ? value : fallback;
}

/** Formats an audio position with fallback when unknown. */
export function formatElapsed(
	position: number | null | undefined,
	duration: number | null | undefined,
	fallback = '—'
): string {
	const elapsed = formatDuration(position, { fallback: '0:00' });
	const total = formatDuration(duration, { fallback });
	return `${elapsed} / ${total}`;
}
