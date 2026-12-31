import type { Snippet } from 'svelte';
import type {
	DetectedMediaUrl,
	GuestLyrics,
	MessageKey,
	NotificationLike,
	ProposalLike,
	QualityInfoLike,
	SearchErrorScope,
	SearchProviderFilter,
	SearchResultLike,
	SearchStatus
} from '@party-player/shared';

export type ButtonVariant =
	'primary' | 'secondary' | 'ghost' | 'danger' | 'dangerGhost' | 'success' | 'sky';

export type ButtonSize = 'xs' | 'sm' | 'md' | 'lg' | 'icon' | 'iconSm';

export type BadgeTone =
	'neutral' | 'accent' | 'emerald' | 'amber' | 'rose' | 'sky' | 'fuchsia' | 'violet';

export type SearchQueueState =
	'idle' | 'submitting' | 'queued' | 'playing' | 'unavailable' | 'local';

export type PlaybackStateKind = 'idle' | 'waiting' | 'playing' | 'paused' | 'loading';

export interface PlaybackViewLike {
	playback_id?: string | null;
	round?: number | null;
	participant?: string | null;
	display_name?: string | null;
	title?: string | null;
	provider?: string | null;
	source_id?: string | null;
	artist?: string | null;
	cached?: boolean;
	origin?: string | null;
	like_count?: number | null;
	liked_by?: string[] | null;
	auto_filled?: boolean;
	quality?: QualityInfoLike | null;
}

export interface PlaybackStatusView {
	playback_id?: string | null;
	playing?: boolean;
	paused?: boolean;
	preparing?: boolean;
	position_secs?: number | null;
	duration_secs?: number | null;
	prepare_progress?: number | null;
}

export interface SkipViewLike {
	playback_id?: string | null;
	outcome?: string | null;
	eligible_voters?: number | null;
	eligible_participants?: string[] | null;
	yes_votes?: number | null;
	no_votes?: number | null;
	votes_cast?: number | null;
	open?: boolean;
	requested_by?: string | null;
	requested_by_name?: string | null;
}

export interface MemberListEntry {
	participant: string;
	display_name: string;
	online?: boolean;
	last_seen_secs?: number | null;
	is_host?: boolean;
}

export interface SearchFieldSuggestion {
	id: string;
	label: string;
	kind?: 'artist' | 'query';
	artist?: string | null;
	provider?: string | null;
	providers?: string[];
	iconUrl?: string | null;
	cached?: boolean;
	local?: boolean;
}

export interface TabItem {
	id: string;
	label: string;
	badge?: string | number | null;
	disabled?: boolean;
}

export interface DropdownMenuItem {
	id: string;
	label: string;
	disabled?: boolean;
	danger?: boolean;
	hint?: string;
}

export interface BottomNavItem {
	id: string;
	label: string;
	icon?: 'search' | 'queue' | 'room';
	badge?: string | number | null;
}

export interface QualityLabelOptions {
	quality?: {
		tier?: string | null;
		codec?: string | null;
		container?: string | null;
		bitrate_kbps?: number | null;
		protocol?: string | null;
		sample_rate_hz?: number | null;
		bit_depth?: number | null;
		channels?: number | null;
	} | null;
}

export interface WaveformMixMarkers {
	startSecs: number;
	endSecs: number;
	incomingPlayAtSecs: number;
	overlapSecs: number;
	style: string;
	failed?: boolean;
}

export interface SearchWorkspaceProps {
	query?: string;
	input?: string;
	status?: SearchStatus;
	items?: SearchResultLike[];
	nextCursor?: string | null;
	error?: string | null;
	errorScope?: SearchErrorScope;
	cursorExpired?: boolean;
	loadingMore?: boolean;
	notice?: string | null;
	suggestions?: SearchFieldSuggestion[];
	suggestionsOpen?: boolean;
	suggestActive?: number;
	suggestionLoading?: boolean;
	providerFilter?: SearchProviderFilter;
	providerUnavailable?: Partial<Record<'youtube' | 'soundcloud', boolean>>;
	artistFilter?: string | null;
	artistFilterProvider?: string | null;
	durationFilterEnabled?: boolean;
	durationFilterMinutes?: number;
	qualityFor?: (item: SearchResultLike) => QualityInfoLike | null | undefined;
	qualityLabelFor?: (item: SearchResultLike) => string;
	qualityLoadingFor?: (item: SearchResultLike) => boolean;
	queueStateFor?: (item: SearchResultLike) => SearchQueueState;
	queueDisabled?: boolean;
	detectedUrl?: DetectedMediaUrl | null;
	detectUrls?: boolean;
	urlResolving?: boolean;
	urlError?: string | null;
	onResolveUrl?: (detected: DetectedMediaUrl) => void;
	readOnly?: boolean;
	autoLoadMore?: boolean;
	compact?: boolean;
	label?: string;
	placeholder?: string;
	submitLabel?: string;
	showSearchField?: boolean;
	showProviderFilters?: boolean;
	class?: string;
	onInput?: (value: string) => void;
	onSubmit?: (query: string) => void;
	onClear?: () => void;
	onSuggestionSelect?: (suggestion: SearchFieldSuggestion, index: number) => void;
	onProviderFilterChange?: (provider: SearchProviderFilter) => void;
	onClearArtistFilter?: () => void;
	onArtistClick?: (artist: string) => void;
	onAdd?: (item: SearchResultLike) => void;
	onLoadMore?: () => void;
	onRetry?: () => void;
	rowActions?: Snippet<[SearchResultLike]>;
	remove?: Snippet<[SearchResultLike]>;
}

export type {
	DetectedMediaUrl,
	GuestLyrics,
	MessageKey,
	NotificationLike,
	ProposalLike,
	QualityInfoLike,
	SearchProviderFilter,
	SearchResultLike
};
