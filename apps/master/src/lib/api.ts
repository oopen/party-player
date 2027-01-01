import { invoke, Channel } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { formatDuration as formatSharedDuration } from '@party-player/shared';
import { cleanArtist, cleanText, normalizeSuggestions } from './discovery';
import {
	extractHostIdentityResult,
	extractToggleLikeOutcome,
	normalizeCollectionPage,
	normalizePowerState,
	normalizeStorageStats,
	normalizeTransferResult,
	type HostIdentityResult,
	type NormalizedCollectionPage,
	type NormalizedPowerState,
	type NormalizedStorageStats,
	type NormalizedTransferResult,
	type ToggleLikeOutcome
} from './library';

// ---------------------------------------------------------------------------
// Contract types (nested fields snake_case, mirrored from the Tauri backend)
// ---------------------------------------------------------------------------

export type JoinPolicy = 'open' | 'approval_required' | 'closed';
export type VoteOutcome = 'open' | 'passed' | 'rejected' | 'expired';
export type SearchOrigin = 'cache' | 'folder';
export type QualityTier = 'lossless' | 'high' | 'medium' | 'low' | 'unknown';

export interface QualityInfo {
	tier: QualityTier;
	codec?: string | null;
	container?: string | null;
	bitrate_kbps?: number | null;
	sample_rate_hz?: number | null;
	bit_depth?: number | null;
	channels?: number | null;
	protocol?: string | null;
}

export type QualityResolutionStatus = 'resolved' | 'unavailable' | 'unsupported';

export interface QualityItemRequest {
	provider: string;
	source_id: string;
}

export interface QualityResolution {
	provider: string;
	source_id: string;
	status: QualityResolutionStatus;
	quality?: QualityInfo | null;
}

export interface QualityResolutionResponse {
	results: QualityResolution[];
}

export interface PendingJoinView {
	participant: string;
	display_name: string;
	sequence: number;
}

export interface MemberView {
	participant: string;
	display_name: string;
	pending_count: number;
	played_count?: number;
	is_host?: boolean;
}

export interface PendingProposalView {
	participant: string;
	display_name: string;
	proposal_id: string;
	title: string;
	submitted_seq: number;
	provider?: string;
	source_id?: string;
	artist?: string | null;
	cached?: boolean;
	origin?: SearchOrigin | null;
	played_count?: number;
	round?: number;
	bpm?: number | null;
	style_tags?: string[];
	analysis_confidence?: number;
	/** True when the Master proposed this track automatically on an empty queue (spec 022). */
	auto_filled?: boolean;
}

export type AutoDjProfile = 'off' | 'smooth' | 'smart';
export type AutoDjMixMode = 'balanced' | 'bold';

export type NotificationCategory = 'guest_presence' | 'skip_votes' | 'likes' | 'queue';
export type NotificationTone = 'info' | 'success' | 'warning';

export interface NotificationEntry {
	id: string;
	event_id: number;
	category: NotificationCategory;
	kind: string;
	group_key: string;
	title: string;
	detail: string;
	tone: NotificationTone;
	timestamp_secs: number;
	read: boolean;
	count: number;
	muted: boolean;
}

export interface NotificationState {
	items: NotificationEntry[];
	unread_count: number;
}

export interface NotificationToast {
	id: string;
	category: NotificationCategory;
	title: string;
	detail: string;
	tone: NotificationTone;
}

export interface NotificationPreferences {
	master_muted: boolean;
	guest_presence: boolean;
	skip_votes: boolean;
	likes: boolean;
	/** Queue-empty and auto-fill category (spec 022); defaults to enabled when omitted. */
	queue?: boolean;
}

export type SupportBlockedReason =
	| 'opted_out'
	| 'no_configured_channel'
	| 'snoozed'
	| 'playback_active'
	| 'party_running'
	| 'first_use_grace'
	| 'scheduled'
	| 'rolling_cap';

export interface SupportPromptState {
	eligible: boolean;
	opt_out: boolean;
	snoozed_until_unix: number | null;
	next_eligible_unix: number | null;
	blocked_reason: SupportBlockedReason | null;
	configured_channel_present: boolean;
}

export interface SupportPromptSettings {
	opt_out: boolean;
	snoozed_until_unix: number | null;
	next_eligible_unix: number | null;
	recent_impressions_unix: number[];
	first_seen_unix: number | null;
}

export interface AppSettings {
	auto_dj_profile: AutoDjProfile;
	/** Smart Auto-DJ mix flavour (spec 023); defaults to balanced. */
	mix_mode?: AutoDjMixMode;
	reccobeats_enabled: boolean;
	allow_audio_upload: boolean;
	search_duration_filter_enabled?: boolean;
	search_duration_filter_minutes?: number;
	/** Older persisted settings may omit this; callers default to all enabled. */
	notifications?: NotificationPreferences;
	/** Custom host display name (spec 022); defaults to "Host". */
	host_name?: string;
	/** Short host badge label; defaults to "Host", empty resets to "Host". */
	host_label?: string;
	/** Queue auto-fill toggle; defaults to enabled. */
	auto_fill_enabled?: boolean;
	/** Pause automatic tag reading on battery/low power; defaults to enabled. */
	pause_analysis_on_battery?: boolean;
	/** Optional live power/scheduler snapshot when the backend includes it. */
	power_state?: PowerState | Record<string, unknown> | null;
	analysis_paused_by_power?: boolean | null;
	analysis_pause_reason?: string | null;
	/** Local-only support reminder preferences (spec 025). */
	support_prompts?: SupportPromptSettings;
	/** Persisted followed artists (spec 029). */
	followed_artists?: FollowedArtist[];
}

/** Host-only platform power state exposed for the Analysis settings panel. */
export interface PowerState {
	on_battery?: boolean | null;
	charging?: boolean | null;
	low_battery?: boolean | null;
	power_saver?: boolean | null;
	battery_percent?: number | null;
	background_paused?: boolean | null;
	background_analysis_paused?: boolean | null;
	reason?: string | null;
	pause_reason?: string | null;
}

export interface RoundView {
	number: number;
	eligible_order: string[];
}

export interface PlaybackView {
	playback_id: string;
	round: number;
	participant: string;
	display_name: string | null;
	title: string;
	provider: string;
	source_id: string;
	artist?: string | null;
	cached?: boolean;
	origin?: SearchOrigin | null;
	played_count?: number;
	like_count: number;
	liked_by: string[];
	/** True when this playback was proposed by queue auto-fill (spec 022). */
	auto_filled?: boolean;
}

export interface HistoryEntry {
	playback_id: string;
	round: number;
	participant: string;
	display_name: string | null;
	title: string;
	provider: string;
	source_id: string;
	artist?: string | null;
	cached?: boolean;
	origin?: SearchOrigin | null;
}

export type HistoryOutcome =
	'playing' | 'completed' | 'skipped_by_vote' | 'skipped_by_host' | 'failed';

export interface TrackHistoryEntry {
	id: string;
	played_at_secs: number;
	playback_id: string;
	round: number;
	participant: string;
	display_name: string | null;
	title: string;
	provider: string;
	source_id: string;
	artist?: string | null;
	cached: boolean;
	origin?: SearchOrigin | null;
	outcome: HistoryOutcome;
	liked: boolean;
	like_count: number;
	skip_yes?: number | null;
	skip_no?: number | null;
	skip_eligible?: number | null;
}

export interface ProviderStatus {
	available: boolean;
	reason: string | null;
	retry_at_secs: number | null;
}

export interface ProviderHealth {
	youtube: ProviderStatus;
	soundcloud: ProviderStatus;
}

export type SkipVoteChoice = 'yes' | 'no';

export interface SkipView {
	playback_id: string;
	outcome: VoteOutcome;
	eligible_voters: number;
	yes_votes: number;
	no_votes: number;
	votes_cast: number;
	open: boolean;
	host_vote?: SkipVoteChoice | null;
	requested_by?: string | null;
	requested_by_name?: string | null;
}

export interface AuditEntry {
	sequence: number;
	event: { type: string; [key: string]: unknown };
}

export interface PartySnapshot {
	party_name: string;
	join_policy: JoinPolicy;
	pending_joins: PendingJoinView[];
	members: MemberView[];
	pending_proposals: PendingProposalView[];
	current_round: RoundView | null;
	current_playback: PlaybackView | null;
	history?: HistoryEntry[];
	skip: SkipView | null;
	audit: AuditEntry[];
	/** Configured short Host badge label (serde default "Host"). */
	host_label?: string;
}

export interface TransitionInsight {
	next_key: string;
	next_title: string | null;
	style: string;
	attached: boolean;
	failed: boolean;
	override: boolean;
	ready: boolean;
	overlap_secs: number;
	outgoing_start_secs: number;
	outgoing_end_secs: number;
	incoming_start_secs: number;
	incoming_play_at_secs: number;
	reasons: string[];
	failure_reason: string | null;
}

export interface TransitionOption {
	style: string;
	label: string;
	available: boolean;
	reason: string | null;
	score: number | null;
	selected: boolean;
}

export interface TransitionOptions {
	next_title: string | null;
	override_style: string | null;
	current_style: string | null;
	options: TransitionOption[];
	failure_reason: string | null;
}

export interface TrackInsight {
	key: string;
	provider: string;
	source_id: string;
	title: string;
	cache_state: 'cached' | 'prefetching' | 'missing' | 'failed';
	cache_bytes: number | null;
	prefetch_progress: number | null;
	prefetch_bytes: number | null;
	analysis_state: 'pending' | 'analyzing' | 'done' | 'failed';
	analysis_source: string;
	analysis_stage: string | null;
	analysis_progress: number | null;
	bpm: number | null;
	bpm_raw: number | null;
	bpm_confidence: number | null;
	musical_key: string | null;
	key_camelot: string | null;
	intro_energy: number | null;
	outro_energy: number | null;
	vocal_score: number | null;
	rms_dbfs: number | null;
	peak_dbfs: number | null;
	style_tags: string[];
	confidence: number;
	error: string | null;
	transition: TransitionInsight | null;
}

export interface LyricsLine {
	time_secs?: number | null;
	text: string;
}

export interface TrackLyrics {
	status: 'synced' | 'plain' | 'instrumental' | 'not_found';
	source: string;
	track_name?: string | null;
	artist_name?: string | null;
	lines: LyricsLine[];
}

export interface PlaybackStatus {
	playing: boolean;
	paused: boolean;
	path: string | null;
	position_secs: number | null;
	duration_secs?: number | null;
	/** Output volume, normalized `0.0..=1.0`. */
	volume: number;
	/** True while the current track is being resolved/downloaded before playback starts. */
	preparing?: boolean;
	/** Download progress fraction `0.0..=1.0` when known (HLS segments). */
	prepare_progress?: number | null;
	/** Bytes downloaded so far while preparing. */
	prepare_bytes?: number;
	/** Audio output underrun/overrun counter since startup. */
	xruns?: number;
	/** Whether the active track can be seeked right now (false while streaming incomplete). */
	seekable?: boolean;
}

export interface SearchSource {
	provider: string;
	source_id: string;
	cached: boolean;
	origin?: SearchOrigin | null;
	quality?: QualityInfo | null;
}

export interface MusicSearchResult {
	provider: string;
	source_id: string;
	title: string;
	/** Canonical artist field from the host discovery contract (legacy `author` is a backend alias). */
	artist: string | null;
	duration_secs: number | null;
	thumbnail_url: string | null;
	/** Whether the result's audio is already cached on this device (host-verified). */
	cached: boolean;
	origin?: SearchOrigin | null;
	/** Whether the result comes from a local folder/library source. */
	local: boolean;
	album?: string | null;
	album_artist?: string | null;
	track_number?: number | null;
	year?: number | null;
	merge_key: string;
	sources: SearchSource[];
	quality?: QualityInfo | null;
}

export interface MusicSearchPage {
	results: MusicSearchResult[];
	next_cursor: string | null;
	artist_filter?: string | null;
	duration_filter?: { enabled: boolean; minutes: number } | null;
}

/** Persisted followed-artist subscription with cached latest tracks (spec 029). */
export interface FollowedArtist {
	name: string;
	provider: string | null;
	followed_at_secs: number;
	last_refreshed_secs: number | null;
	last_attempt_secs: number | null;
	last_error: string | null;
	tracks: MusicSearchResult[];
}

export interface SearchSuggestion {
	kind: 'artist' | 'query';
	text: string;
	artist?: string | null;
	provider?: string | null;
	/** Additive merged provider identifiers, primary provider first when present. */
	providers?: string[];
	icon_url?: string | null;
	cached: boolean;
	local: boolean;
}

export interface Waveform {
	playback_id: string | null;
	peaks: number[];
	ready: boolean;
	/** Decoded duration fallback when the container exposes no duration. */
	duration_secs?: number | null;
	/** `idle`, `loading`, `ready` or `unavailable`. */
	status?: string;
	error?: string | null;
}

export type CollectionAnalysisState = 'unanalyzed' | 'pending' | 'analyzing' | 'done' | 'failed';
export type CollectionTrackOrigin = 'folder' | 'cache';

export interface CollectionFolder {
	id: string;
	name: string;
	path: string;
	/** How the folder is stored: native path on desktop, SAF tree on Android. */
	location_kind?: 'path' | 'tree';
	track_count: number;
	analyzed_count: number;
	pending_count: number;
	failed_count: number;
	available: boolean;
	added_at_secs: number;
	last_scanned_secs: number | null;
	/** Optional resumable scan metadata (spec 022). */
	scan_state?: string | null;
	scan_progress?: number | null;
	/** Live number of entries discovered while a SAF scan is in progress (spec 030). */
	scan_discovered_count?: number | null;
	/** On-demand DJ analysis and background tag-probing counts (spec 030). */
	unanalyzed_count?: number;
	metadata_probed_count?: number;
	metadata_pending_count?: number;
}

export interface CollectionTrack {
	key: string;
	provider: string;
	source_id: string;
	title: string;
	artist: string | null;
	duration_secs: number | null;
	cached: boolean;
	origin: CollectionTrackOrigin;
	folder_id: string | null;
	folder_name: string | null;
	file_name: string | null;
	added_at_secs: number | null;
	file_size: number | null;
	analysis_state: CollectionAnalysisState;
	analysis_stage: string | null;
	analysis_progress: number | null;
	analysis_error: string | null;
	analysis_source: string;
	bpm: number | null;
	bpm_raw: number | null;
	bpm_confidence: number | null;
	musical_key: string | null;
	key_camelot: string | null;
	intro_energy: number | null;
	outro_energy: number | null;
	vocal_score: number | null;
	rms_dbfs: number | null;
	peak_dbfs: number | null;
	style_tags: string[];
	confidence: number;
	analyzed_at_secs: number | null;
	/** Rich tags read from local audio headers (spec 022, additive/optional). */
	album?: string | null;
	album_artist?: string | null;
	genre?: string | null;
	year?: number | null;
	track_number?: number | null;
	disc_number?: number | null;
	/** Liked state/count joined from the likes store. */
	liked?: boolean;
	like_count?: number;
	/** Local container/codec hint and waveform availability. */
	format?: string | null;
	container_format?: string | null;
	codec?: string | null;
	bitrate_kbps?: number | null;
	sample_rate_hz?: number | null;
	bit_depth?: number | null;
	channels?: number | null;
	quality?: QualityInfo | null;
	waveform_available?: boolean;
	/** Whether lightweight tag/duration metadata has been probed (spec 030). */
	metadata_probed?: boolean;
}

export interface CollectionSnapshot {
	folders?: CollectionFolder[];
	tracks?: CollectionTrack[];
	pending_count: number;
	analyzing_count: number;
	/** Optional thin summary fields when the backend omits full track arrays. */
	revision?: number;
	total_tracks?: number;
	folder_track_count?: number;
	cache_track_count?: number;
	analyzed_track_count?: number;
	failed_track_count?: number;
	/** On-demand DJ analysis and background tag-probing counts (spec 030). */
	unanalyzed_count?: number;
	metadata_probed_count?: number;
	metadata_pending_count?: number;
}

/** Lightweight collection progress event payload (spec 032; no track array). */
export interface CollectionSummary {
	folders?: CollectionFolder[];
	pending_count: number;
	analyzing_count: number;
	revision?: number;
	unanalyzed_count?: number;
	metadata_probed_count?: number;
	metadata_pending_count?: number;
}

/** Incremental track update emitted while background metadata is probed (spec 032). */
export interface CollectionMetadataDelta {
	revision?: number;
	tracks: CollectionTrack[];
}

export type CollectionQuerySort =
	'title' | 'artist' | 'album' | 'duration' | 'bpm' | 'year' | 'recent' | 'likes';

/** Host-only collection query DTO matching `CollectionQueryDto`. */
export interface CollectionQuery {
	query: string;
	origin: CollectionTrackOrigin | 'all';
	liked_only: boolean;
	style: string | null;
	artist: string | null;
	album: string | null;
	genre: string | null;
	year_from: number | null;
	year_to: number | null;
	format?: string | null;
	sort: CollectionQuerySort;
	limit: number;
	offset: number;
}

export interface CollectionPage {
	items: CollectionTrack[];
	total: number;
	revision?: number | null;
	has_more?: boolean;
	next_offset?: number | null;
}

export interface CollectionFilterOptions {
	artists: string[];
	albums: string[];
	genres: string[];
	years: number[];
}

export type CacheClearScope =
	| 'audio'
	| 'thumbnails'
	| 'lyrics'
	| 'models'
	| 'analyses'
	| 'waveforms'
	| 'inference_cache'
	| 'all_derived';

/** Loose storage DTO normalized defensively by `normalizeStorageStats`. */
export interface StorageStats {
	categories?: Array<{
		key?: string;
		scope?: string;
		label?: string;
		bytes?: number;
		size_bytes?: number;
		files?: number;
		detail?: string;
	}>;
	total_bytes?: number;
	free_bytes?: number | null;
	[key: string]: unknown;
}

export type StorageStatsNormalized = NormalizedStorageStats;

export interface GuestServerInfo {
	base_url: string;
	local_url: string;
	invite_url: string;
	screen_url?: string;
	qr_svg: string;
	port: number;
	mdns_service_name: string | null;
	mdns_host: string | null;
	mdns_error: string | null;
}

export interface GuestInviteView {
	lan_invite_url: string;
	public_invite_url?: string | null;
	lan_qr_svg: string;
	public_qr_svg?: string | null;
}

export interface TunnelStatus {
	active: boolean;
	public_url: string | null;
	provider: string;
	error: string | null;
}

export interface RuntimeStatus {
	active: boolean;
	guest_running: boolean;
	info: GuestServerInfo | null;
	tunnel: TunnelStatus;
	public_invite_url?: string | null;
	public_qr_svg?: string | null;
	error: string | null;
	/** True when the persisted preferred port was busy and an ephemeral port was used. */
	preferred_port_fallback?: boolean;
	/** Persisted preferred guest-server port, when known. */
	preferred_port?: number | null;
}

export interface AppInfo {
	name: string;
	version: string;
	target: string;
	/** Current Git branch in development builds; absent/null in release builds. */
	git_branch?: string | null;
	/** Short Git commit in development builds; absent/null in release builds. */
	git_commit?: string | null;
}

/** Persisted update lifecycle state owned by the backend (additive contract). */
export interface UpdateState {
	schema_version?: number;
	pending_target?: string | null;
	last_notified_version?: string | null;
	dismissed_tag?: string | null;
	last_checked_at_secs?: number | null;
}

export type UpdateInstallMethod = 'none' | 'desktop-updater' | 'android-apk';

export interface UpdateStatus {
	current_version: string;
	target: string;
	latest_version: string | null;
	latest_tag: string | null;
	update_available: boolean;
	release_url: string | null;
	published_at: string | null;
	notes: string | null;
	download_url: string | null;
	download_label: string | null;
	download_asset_name: string | null;
	download_asset_sha256: string | null;
	download_asset_size: number | null;
	install_method: UpdateInstallMethod;
	updater_error: string | null;
	checked_at_secs: number;
}

export type UpdateEvent =
	| { event: 'started'; content_length: number | null }
	| { event: 'progress'; chunk_length: number }
	| { event: 'finished' }
	| { event: 'installing' }
	| { event: 'permission_required' };

export interface GuestPresence {
	participant: string;
	display_name: string;
	online: boolean;
	last_seen_secs: number | null;
}

export interface PartyNotice {
	level: 'info' | 'success' | 'warning' | 'error';
	message: string;
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

export const getSnapshot = () => invoke<PartySnapshot>('get_snapshot');
export const getPlaybackStatus = () => invoke<PlaybackStatus>('get_playback_status');
export const getTrackInsights = () => invoke<TrackInsight[]>('get_track_insights');
export const getTransitionOptions = () => invoke<TransitionOptions>('get_transition_options');
export const setTransitionOverride = (style: string | null) =>
	invoke<TransitionOptions>('set_transition_override', { style });
export const analyzeTrackNow = (provider: string, sourceId: string) =>
	invoke<void>('analyze_track_now', { provider, sourceId });
export const getLyrics = (
	provider: string,
	sourceId: string,
	title: string,
	durationSecs: number | null = null,
	artist: string | null = null
) =>
	invoke<TrackLyrics>('get_lyrics', {
		provider,
		sourceId,
		title,
		artist,
		durationSecs
	});
export const getRuntimeStatus = () => invoke<RuntimeStatus>('get_runtime_status');
export const startParty = () => invoke<RuntimeStatus>('start_party');
export const stopParty = () => invoke<RuntimeStatus>('stop_party');
export const startNewRoom = () => invoke<PartySnapshot>('start_new_room');
export const pausePlayback = () => invoke<PlaybackStatus>('pause_playback');
export const resumePlayback = () => invoke<PlaybackStatus>('resume_playback');
export const skipCurrent = () => invoke<PartySnapshot>('skip_current');
export const moderateSkipCurrent = () => invoke<PartySnapshot>('moderate_skip_current');
export const toggleCurrentLike = () => invoke<PartySnapshot>('toggle_current_like');
export const openSkipVote = () => invoke<PartySnapshot>('open_skip_vote');
export const requestSkipVote = () => invoke<PartySnapshot>('request_skip_vote');
export const setPlaybackVolume = (volume: number) =>
	invoke<PlaybackStatus>('set_playback_volume', { volume });
export const seekPlayback = (positionSecs: number) =>
	invoke<PlaybackStatus>('seek_playback', { positionSecs });
export const getCurrentWaveform = () => invoke<Waveform>('get_current_waveform');
export const hostAddTrack = (
	provider: string,
	sourceId: string,
	title: string,
	artist: string | null = null
) => invoke<PartySnapshot>('host_add_track', { provider, sourceId, title, artist });
export const removePendingProposal = (proposalId: string) =>
	invoke<PartySnapshot>('remove_pending_proposal', { proposalId });
export const searchMusicPage = (
	query: string,
	cursor: string | null = null,
	limit = 8,
	artist: string | null = null
) => invoke<MusicSearchPage>('search_music_page', { query, cursor, limit, artist });
export async function searchMusicSuggestions(query: string): Promise<SearchSuggestion[]> {
	const response = await invoke<unknown>('search_music_suggestions', { query });
	return enrichSuggestionProviders(response, normalizeSuggestions(response));
}

function normalizeSuggestionProviders(primary: unknown, providers: unknown): string[] {
	const result: string[] = [];
	const seen = new Set<string>();
	const add = (value: unknown) => {
		if (typeof value !== 'string') return;
		const clean = cleanText(value).toLowerCase();
		if (!clean || seen.has(clean)) return;
		seen.add(clean);
		result.push(clean);
	};
	add(primary);
	if (Array.isArray(providers)) {
		for (const entry of providers) add(entry);
	} else if (typeof providers === 'string') {
		add(providers);
	}
	return result;
}

function rawSuggestionRecord(entry: unknown): {
	key: string;
	providers: string[];
	cached: boolean;
	local: boolean;
} | null {
	if (typeof entry === 'string') {
		const text = cleanText(entry);
		if (!text) return null;
		return {
			key: `query:${text.toLowerCase()}`,
			providers: [],
			cached: false,
			local: false
		};
	}
	if (!entry || typeof entry !== 'object') return null;
	const record = entry as Record<string, unknown>;
	const rawKind = typeof record.kind === 'string' ? record.kind.trim().toLowerCase() : '';
	const artistText = cleanArtist(record.artist);
	const rawText =
		typeof record.text === 'string'
			? record.text
			: typeof record.label === 'string'
				? record.label
				: typeof record.query === 'string'
					? record.query
					: '';
	const text = cleanText(rawText) || (artistText ?? '');
	if (!text) return null;
	const kind =
		rawKind === 'artist'
			? 'artist'
			: rawKind === 'query'
				? 'query'
				: artistText
					? 'artist'
					: 'query';
	const keyText = kind === 'artist' ? (artistText ?? text) : text;
	return {
		key: `${kind}:${keyText.toLowerCase()}`,
		providers: normalizeSuggestionProviders(record.provider, record.providers),
		cached: record.cached === true || Boolean(record.cached),
		local: record.local === true || Boolean(record.local)
	};
}

function enrichSuggestionProviders(
	raw: unknown,
	normalized: SearchSuggestion[]
): SearchSuggestion[] {
	let list: unknown = raw;
	if (raw && !Array.isArray(raw) && typeof raw === 'object' && 'suggestions' in raw) {
		list = (raw as { suggestions?: unknown }).suggestions;
	}
	const rawRecords = Array.isArray(list) ? list : [];
	const byKey = new Map<string, { providers: string[]; cached: boolean; local: boolean }>();
	for (const entry of rawRecords) {
		const parsed = rawSuggestionRecord(entry);
		if (!parsed) continue;
		const existing = byKey.get(parsed.key);
		if (existing) {
			for (const provider of parsed.providers) {
				if (!existing.providers.includes(provider)) existing.providers.push(provider);
			}
			existing.cached = existing.cached || parsed.cached;
			existing.local = existing.local || parsed.local;
		} else {
			byKey.set(parsed.key, {
				providers: [...parsed.providers],
				cached: parsed.cached,
				local: parsed.local
			});
		}
	}
	return normalized.map((suggestion) => {
		const key =
			suggestion.kind === 'artist'
				? `artist:${(suggestion.artist ?? suggestion.text).toLowerCase()}`
				: `query:${suggestion.text.toLowerCase()}`;
		const extra = byKey.get(key);
		const providers = normalizeSuggestionProviders(suggestion.provider, [
			...(suggestion.providers ?? []),
			...(extra?.providers ?? [])
		]);
		const next: SearchSuggestion = {
			...suggestion,
			cached: suggestion.cached || Boolean(extra?.cached),
			local: suggestion.local || Boolean(extra?.local)
		};
		if (providers.length > 0) next.providers = providers;
		return next;
	});
}
export async function resolveMusicQuality(
	items: QualityItemRequest[]
): Promise<QualityResolution[]> {
	const response = await invoke<QualityResolutionResponse | QualityResolution[]>(
		'resolve_music_quality',
		{ items }
	);
	const results = Array.isArray(response)
		? response
		: Array.isArray(response?.results)
			? response.results
			: [];
	return results
		.filter(
			(entry): entry is QualityResolution =>
				Boolean(entry) && typeof entry.provider === 'string' && typeof entry.source_id === 'string'
		)
		.map((entry) => ({
			provider: entry.provider,
			source_id: entry.source_id,
			status:
				entry.status === 'resolved' ||
				entry.status === 'unavailable' ||
				entry.status === 'unsupported'
					? entry.status
					: 'unavailable',
			quality: entry.quality ?? null
		}));
}
export const setJoinPolicy = (policy: JoinPolicy) =>
	invoke<PartySnapshot>('set_join_policy', { policy });
export const kickParticipant = (participant: string) =>
	invoke<PartySnapshot>('kick_participant', { participant });
export const approveJoin = (participant: string) =>
	invoke<PartySnapshot>('approve_join', { participant });
export const rejectJoin = (participant: string) =>
	invoke<PartySnapshot>('reject_join', { participant });
export const openKioskWindow = () => invoke<void>('open_kiosk_window');
export const getAppInfo = () => invoke<AppInfo>('get_app_info');
export const checkForUpdate = () => invoke<UpdateStatus>('check_for_update');
export const openUpdateUrl = (url: string) => invoke<void>('open_update_url', { url });
export const getUpdateState = () => invoke<UpdateState>('get_update_state');
export const markUpdateInstallStarted = (version: string) =>
	invoke<void>('mark_update_install_started', { version });
export const takeUpdateInstalledNotification = () =>
	invoke<string | null>('take_update_installed_notification');
export const setUpdateBannerDismissed = (tag: string) =>
	invoke<void>('set_update_banner_dismissed', { tag });
export const installSelfUpdate = (onEvent: (event: UpdateEvent) => void) => {
	const channel = new Channel<UpdateEvent>();
	channel.onmessage = onEvent;
	return invoke<void>('install_self_update', { onEvent: channel });
};
export const downloadAndInstallAndroidUpdate = (
	url: string,
	sha256: string,
	version: string,
	onEvent: (event: UpdateEvent) => void
) => {
	const channel = new Channel<UpdateEvent>();
	channel.onmessage = onEvent;
	return invoke<string>('download_and_install_android_update', {
		url,
		sha256,
		version,
		onEvent: channel
	});
};
export const makeQrSvg = (url: string) => invoke<string>('make_qr_svg', { url });
export const getPresence = () => invoke<GuestPresence[]>('get_presence');
export const hostVoteSkip = (choice: 'yes' | 'no') =>
	invoke<PartySnapshot>('host_vote_skip', { choice });
export const getSettings = () => invoke<AppSettings>('get_settings');
export const getNotifications = () => invoke<NotificationState>('get_notifications');
export const markNotificationRead = (id: string) =>
	invoke<NotificationState | null>('mark_notification_read', { id });
export const markAllNotificationsRead = () =>
	invoke<NotificationState | null>('mark_all_notifications_read');
export const clearNotifications = () => invoke<NotificationState | null>('clear_notifications');
export const setNotificationPreferences = (preferences: NotificationPreferences) =>
	invoke<AppSettings>('set_notification_preferences', { preferences });
export const rotateInviteToken = () => invoke<GuestInviteView>('rotate_invite_token');
export const revokeGuestSessions = () => invoke<RuntimeStatus | null>('revoke_guest_sessions');
export const resetPreferredPort = () => invoke<RuntimeStatus | null>('reset_preferred_port');
export const getHistory = () => invoke<TrackHistoryEntry[]>('get_history');
export const getCollection = () => invoke<CollectionSnapshot>('get_collection');
export const addCollectionFolder = (path: string) =>
	invoke<CollectionSnapshot>('add_collection_folder', { path });
export const pickCollectionFolders = () => invoke<CollectionSnapshot>('pick_collection_folders');
export const rescanCollectionFolder = (folderId: string) =>
	invoke<CollectionSnapshot>('rescan_collection_folder', { folderId });
export const removeCollectionFolder = (folderId: string) =>
	invoke<CollectionSnapshot>('remove_collection_folder', { folderId });
export const setTagReadingPaused = (paused: boolean) =>
	invoke<CollectionSummary>('set_tag_reading_paused', { paused });
export const stopTagReading = () => invoke<CollectionSummary>('stop_tag_reading');
export const stopCollectionBackgroundAnalysis = () =>
	invoke<CollectionSnapshot>('stop_collection_background_analysis');
export const getProviderHealth = () => invoke<ProviderHealth>('get_provider_health');
export const checkProviderHealth = () => invoke<ProviderHealth>('check_provider_health');
export const setAutoDjProfile = (profile: AutoDjProfile) =>
	invoke<AppSettings>('set_auto_dj_profile', { profile });
export const setMixMode = (mode: AutoDjMixMode) => invoke<AppSettings>('set_mix_mode', { mode });
export const setReccobeatsEnabled = (enabled: boolean) =>
	invoke<AppSettings>('set_reccobeats_enabled', { enabled });
export const setSearchDurationFilter = (enabled: boolean, minutes: number) =>
	invoke<AppSettings>('set_search_duration_filter', { enabled, minutes });

// ---------------------------------------------------------------------------
// Followed artist subscriptions (spec 029)
// ---------------------------------------------------------------------------

function followedText(value: unknown): string | null {
	if (typeof value !== 'string') return null;
	const clean = value.replace(/[\u0000-\u001f\u007f]/g, ' ').trim();
	return clean || null;
}

function followedNumber(value: unknown): number | null {
	if (typeof value === 'number' && Number.isFinite(value)) return value;
	if (typeof value === 'string' && value.trim()) {
		const parsed = Number(value);
		if (Number.isFinite(parsed)) return parsed;
	}
	return null;
}

function followedSeconds(value: unknown): number | null {
	const parsed = followedNumber(value);
	return parsed != null && parsed >= 0 ? Math.floor(parsed) : null;
}

function normalizeSearchOriginValue(value: unknown): SearchOrigin | null {
	return value === 'cache' || value === 'folder' ? value : null;
}

function normalizeQualityInfoValue(raw: unknown): QualityInfo | null {
	if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
	const record = raw as Record<string, unknown>;
	const tierValue = record.tier;
	const tier: QualityTier =
		tierValue === 'lossless' ||
		tierValue === 'high' ||
		tierValue === 'medium' ||
		tierValue === 'low' ||
		tierValue === 'unknown'
			? tierValue
			: 'unknown';
	const optionalNumber = (value: unknown): number | null => {
		const parsed = followedNumber(value);
		return parsed;
	};
	return {
		tier,
		codec: followedText(record.codec),
		container: followedText(record.container),
		bitrate_kbps: optionalNumber(record.bitrate_kbps),
		sample_rate_hz: optionalNumber(record.sample_rate_hz),
		bit_depth: optionalNumber(record.bit_depth),
		channels: optionalNumber(record.channels),
		protocol: followedText(record.protocol)
	};
}

function normalizeFollowedTrack(raw: unknown): MusicSearchResult | null {
	if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
	const record = raw as Record<string, unknown>;
	const provider = followedText(record.provider);
	const sourceId = followedText(record.source_id) ?? followedText(record.sourceId);
	if (!provider || !sourceId) return null;
	const origin = normalizeSearchOriginValue(record.origin);
	const rawSources = Array.isArray(record.sources) ? record.sources : [];
	const sources: SearchSource[] = [];
	for (const entry of rawSources) {
		if (!entry || typeof entry !== 'object' || Array.isArray(entry)) continue;
		const sourceRecord = entry as Record<string, unknown>;
		const sourceProvider = followedText(sourceRecord.provider);
		const sourceIdValue =
			followedText(sourceRecord.source_id) ?? followedText(sourceRecord.sourceId);
		if (!sourceProvider || !sourceIdValue) continue;
		sources.push({
			provider: sourceProvider,
			source_id: sourceIdValue,
			cached: Boolean(sourceRecord.cached),
			origin: normalizeSearchOriginValue(sourceRecord.origin),
			quality: normalizeQualityInfoValue(sourceRecord.quality)
		});
	}
	const duration = followedNumber(record.duration_secs);
	const trackNumber = followedNumber(record.track_number);
	const year = followedNumber(record.year);
	return {
		provider,
		source_id: sourceId,
		title: followedText(record.title) ?? sourceId,
		artist: followedText(record.artist) ?? followedText(record.author),
		duration_secs: duration != null && duration >= 0 ? duration : null,
		thumbnail_url: followedText(record.thumbnail_url),
		cached: Boolean(record.cached),
		origin,
		local: Boolean(record.local) || origin === 'folder',
		album: followedText(record.album),
		album_artist: followedText(record.album_artist),
		track_number: trackNumber != null && trackNumber > 0 ? Math.floor(trackNumber) : null,
		year: year != null && year >= 1000 && year <= 2999 ? Math.floor(year) : null,
		merge_key: followedText(record.merge_key) ?? `${provider}:${sourceId}`,
		sources,
		quality: normalizeQualityInfoValue(record.quality)
	};
}

/** Defensively normalizes the `FollowedArtist[]` payload from commands and events. */
export function normalizeFollowedArtists(raw: unknown): FollowedArtist[] {
	if (!Array.isArray(raw)) return [];
	const result: FollowedArtist[] = [];
	const seen = new Set<string>();
	for (const entry of raw) {
		if (!entry || typeof entry !== 'object' || Array.isArray(entry)) continue;
		const record = entry as Record<string, unknown>;
		const name = followedText(record.name);
		if (!name) continue;
		const key = name.toLowerCase();
		if (seen.has(key)) continue;
		seen.add(key);
		const rawTracks = Array.isArray(record.tracks) ? record.tracks : [];
		const tracks = rawTracks
			.map((track) => normalizeFollowedTrack(track))
			.filter((track): track is MusicSearchResult => track !== null);
		result.push({
			name,
			provider: followedText(record.provider),
			followed_at_secs: followedSeconds(record.followed_at_secs) ?? 0,
			last_refreshed_secs: followedSeconds(record.last_refreshed_secs),
			last_attempt_secs: followedSeconds(record.last_attempt_secs),
			last_error: followedText(record.last_error),
			tracks
		});
	}
	return result;
}

export async function getFollowedArtists(): Promise<FollowedArtist[]> {
	const raw = await invoke<unknown>('get_followed_artists');
	return normalizeFollowedArtists(raw);
}

export async function setFollowedArtist(
	name: string,
	provider: string | null,
	followed: boolean
): Promise<FollowedArtist[]> {
	const raw = await invoke<unknown>('set_followed_artist', { name, provider, followed });
	return normalizeFollowedArtists(raw);
}

export async function refreshFollowedArtists(): Promise<FollowedArtist[]> {
	const raw = await invoke<unknown>('refresh_followed_artists', {});
	return normalizeFollowedArtists(raw);
}

// ---------------------------------------------------------------------------
// Spec 022 commands (defensive against older backend builds)
// ---------------------------------------------------------------------------

/** True when an invoke error indicates a missing command or command argument shape. */
export function isUnsupportedCommandError(error: unknown): boolean {
	const raw = errorMessage(error).toLowerCase();
	return (
		/command\s+[`'"]?[\w-]+[`'"]?\s+not found/.test(raw) ||
		/unknown command/.test(raw) ||
		/command\s+[`'"]?[\w-]+[`'"]?\s+not registered/.test(raw) ||
		/not registered in invoke_handler/.test(raw) ||
		/invalid command/.test(raw) ||
		/unsupported command/.test(raw) ||
		/missing required key/.test(raw) ||
		/invalid args/.test(raw)
	);
}

async function invokeAttempts<T>(
	attempts: Array<{ command: string; args: Record<string, unknown> }>
): Promise<T> {
	let lastError: unknown;
	for (const attempt of attempts) {
		try {
			return await invoke<T>(attempt.command, attempt.args);
		} catch (error) {
			lastError = error;
			if (!isUnsupportedCommandError(error)) throw error;
		}
	}
	throw lastError;
}

/** Host-only paginated/filtered library query. Falls back to client filtering when absent. */
export async function queryCollection(query: CollectionQuery): Promise<NormalizedCollectionPage> {
	const raw = await invokeAttempts<unknown>([
		{ command: 'query_collection', args: { query } },
		{ command: 'query_collection_page', args: { query } },
		{ command: 'get_collection_page', args: { query } },
		{ command: 'get_collection_query', args: { query } },
		{ command: 'query_collection', args: { request: query } },
		{ command: 'query_collection', args: { filter: query } },
		{ command: 'query_collection', args: { ...query } },
		{ command: 'get_collection_page', args: { ...query } }
	]);
	return normalizeCollectionPage(raw, query.offset ?? 0);
}

/** Bounded filter option lists from the backend when available (spec 022). */
export async function getCollectionFilterOptions(): Promise<CollectionFilterOptions | null> {
	let raw: unknown;
	try {
		raw = await invokeAttempts<unknown>([
			{ command: 'get_collection_filter_options', args: {} },
			{ command: 'collection_filter_options', args: {} },
			{ command: 'get_collection_filters', args: {} }
		]);
	} catch {
		return null;
	}
	if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
	const record = raw as Record<string, unknown>;
	const stringList = (value: unknown): string[] =>
		Array.isArray(value)
			? value
					.filter((item): item is string => typeof item === 'string')
					.map((item) => item.trim())
					.filter(Boolean)
			: [];
	const yearList = Array.isArray(record.years)
		? record.years
				.filter((item): item is number => typeof item === 'number' && Number.isFinite(item))
				.map((item) => Math.floor(item))
				.filter((item) => item >= 1000 && item <= 2999)
		: [];
	return {
		artists: stringList(record.artists),
		albums: stringList(record.albums),
		genres: stringList(record.genres),
		years: yearList
	};
}

export async function toggleTrackLike(
	provider: string,
	sourceId: string
): Promise<ToggleLikeOutcome> {
	const raw = await invokeAttempts<unknown>([
		{ command: 'toggle_track_like', args: { provider, sourceId } },
		{ command: 'toggle_track_like', args: { provider, source_id: sourceId } }
	]);
	return extractToggleLikeOutcome(raw);
}

export async function setHostIdentity(hostName: string): Promise<HostIdentityResult> {
	// The badge label is fixed to "Host"; only the Master display name is editable.
	const raw = await invokeAttempts<unknown>([
		{ command: 'set_host_identity', args: { hostName, hostLabel: 'Host' } },
		{ command: 'set_host_identity', args: { host_name: hostName, host_label: 'Host' } }
	]);
	return extractHostIdentityResult(raw);
}

export async function setAutoFillEnabled(enabled: boolean): Promise<AppSettings> {
	return invokeAttempts<AppSettings>([
		{ command: 'set_auto_fill_enabled', args: { enabled } },
		{ command: 'set_autofill_enabled', args: { enabled } },
		{ command: 'set_auto_fill', args: { enabled } }
	]);
}

export const requestAutoFill = () => invoke<PartySnapshot>('request_auto_fill');

// Spec 026: URL resolution, share intake and safe external opening.
export const resolveMusicUrl = (url: string) =>
	invoke<MusicSearchResult>('resolve_music_url', { url });
export const takeSharedUrl = () => invoke<string | null>('take_shared_url');
export const openExternalUrl = (url: string) => invoke<void>('open_external_url', { url });

export async function setPauseAnalysisOnBattery(enabled: boolean): Promise<AppSettings> {
	return invokeAttempts<AppSettings>([
		{ command: 'set_pause_analysis_on_battery', args: { enabled } },
		{ command: 'set_analysis_pause_on_battery', args: { enabled } }
	]);
}

export async function getPowerStatus(): Promise<NormalizedPowerState | null> {
	let raw: unknown;
	try {
		raw = await invokeAttempts<unknown>([
			{ command: 'get_power_status', args: {} },
			{ command: 'get_power_state', args: {} },
			{ command: 'get_analysis_power_status', args: {} },
			{ command: 'get_analysis_status', args: {} }
		]);
	} catch {
		return null;
	}
	return normalizePowerState(raw);
}

/** Returns normalized storage stats, or null when the command is unsupported. */
export async function getStorageStats(): Promise<NormalizedStorageStats | null> {
	let raw: unknown;
	try {
		raw = await invokeAttempts<unknown>([
			{ command: 'get_storage_stats', args: {} },
			{ command: 'storage_stats', args: {} }
		]);
	} catch (error) {
		if (isUnsupportedCommandError(error)) return null;
		throw error;
	}
	return normalizeStorageStats(raw);
}

export async function clearCache(scope: CacheClearScope): Promise<unknown> {
	return invokeAttempts<unknown>([
		{ command: 'clear_cache', args: { scope } },
		{ command: 'clear_derived_cache', args: { scope } }
	]);
}

export async function exportLibrary(includePaths: boolean): Promise<NormalizedTransferResult> {
	const raw = await invokeAttempts<unknown>([
		{ command: 'export_library_data', args: { includePaths } },
		{ command: 'export_library', args: { includePaths } },
		{ command: 'export_data', args: { includePaths } },
		{ command: 'export_library', args: { include_paths: includePaths } }
	]);
	return normalizeTransferResult(raw, 'export');
}

export async function importLibrary(mode: 'merge' | 'replace'): Promise<NormalizedTransferResult> {
	const raw = await invokeAttempts<unknown>([
		{ command: 'import_library_data', args: { mode } },
		{ command: 'import_library', args: { mode } },
		{ command: 'import_data', args: { mode } }
	]);
	return normalizeTransferResult(raw, 'import');
}

// ---------------------------------------------------------------------------
// Spec 025 support reminder commands (defensive against older backend builds)
// ---------------------------------------------------------------------------

const SUPPORT_BLOCKED_REASONS: readonly SupportBlockedReason[] = [
	'opted_out',
	'no_configured_channel',
	'snoozed',
	'playback_active',
	'party_running',
	'first_use_grace',
	'scheduled',
	'rolling_cap'
];

function normalizeSupportPromptDto(raw: unknown): SupportPromptState | null {
	if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
	const record = raw as Record<string, unknown>;
	const eligible = record.eligible;
	const optOut = record.opt_out;
	const configuredChannelPresent = record.configured_channel_present;
	if (
		typeof eligible !== 'boolean' ||
		typeof optOut !== 'boolean' ||
		typeof configuredChannelPresent !== 'boolean'
	) {
		return null;
	}
	const nullableUnix = (value: unknown): number | null | undefined => {
		if (value === null || value === undefined) return null;
		if (typeof value !== 'number' || !Number.isFinite(value) || value < 0) return undefined;
		return Math.floor(value);
	};
	const snoozed = nullableUnix(record.snoozed_until_unix);
	const nextEligible = nullableUnix(record.next_eligible_unix);
	if (snoozed === undefined || nextEligible === undefined) return null;
	const blocked = record.blocked_reason ?? null;
	if (
		blocked !== null &&
		(typeof blocked !== 'string' ||
			!SUPPORT_BLOCKED_REASONS.includes(blocked as SupportBlockedReason))
	) {
		return null;
	}
	return {
		eligible,
		opt_out: optOut,
		snoozed_until_unix: snoozed,
		next_eligible_unix: nextEligible,
		blocked_reason: blocked as SupportBlockedReason | null,
		configured_channel_present: configuredChannelPresent
	};
}

/** Host-only support reminder state. Returns null on older backend builds or IPC errors. */
export async function getSupportPromptState(): Promise<SupportPromptState | null> {
	try {
		const raw = await invoke<unknown>('get_support_prompt_state', {});
		return normalizeSupportPromptDto(raw);
	} catch {
		return null;
	}
}

async function invokeSupportPromptMutation(
	attempts: Array<{ command: string; args: Record<string, unknown> }>
): Promise<SupportPromptState | null> {
	try {
		const raw = await invokeAttempts<unknown>(attempts);
		return normalizeSupportPromptDto(raw);
	} catch {
		return null;
	}
}

/** Records that an eligible reminder was actually shown; returns the updated state. */
export function recordSupportPromptShown(): Promise<SupportPromptState | null> {
	return invokeSupportPromptMutation([{ command: 'record_support_prompt_shown', args: {} }]);
}

/** Snoozes reminders for the given number of days (backend default 14 when null). */
export function snoozeSupportPrompt(
	days: number | null = null
): Promise<SupportPromptState | null> {
	return invokeSupportPromptMutation([{ command: 'snooze_support_prompt', args: { days } }]);
}

/** Persists the permanent reminder opt-out preference and returns the updated state. */
export function setSupportPromptOptOut(optOut: boolean): Promise<SupportPromptState | null> {
	return invokeSupportPromptMutation([
		{ command: 'set_support_prompt_opt_out', args: { optOut } },
		{ command: 'set_support_prompt_opt_out', args: { opt_out: optOut } }
	]);
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

export const PARTY_EVENT = {
	state: 'party://state',
	playback: 'party://playback',
	insights: 'party://insights',
	presence: 'party://presence',
	runtime: 'party://runtime',
	notice: 'party://notice',
	waveform: 'party://waveform',
	history: 'party://history',
	providers: 'party://providers',
	collection: 'party://collection',
	collectionProgress: 'party://collection-progress',
	collectionMetadata: 'party://collection-metadata',
	notifications: 'party://notifications',
	notificationToast: 'party://notification-toast',
	followedArtists: 'party://followed-artists'
} as const;

export function onPartyState(handler: (snapshot: PartySnapshot) => void): Promise<UnlistenFn> {
	return listen<PartySnapshot>(PARTY_EVENT.state, (event) => handler(event.payload));
}

export function onPartyPlayback(handler: (status: PlaybackStatus) => void): Promise<UnlistenFn> {
	return listen<PlaybackStatus>(PARTY_EVENT.playback, (event) => handler(event.payload));
}

export function onPartyRuntime(handler: (runtime: RuntimeStatus) => void): Promise<UnlistenFn> {
	return listen<RuntimeStatus>(PARTY_EVENT.runtime, (event) => handler(event.payload));
}

export function onPartyPresence(handler: (presence: GuestPresence[]) => void): Promise<UnlistenFn> {
	return listen<GuestPresence[]>(PARTY_EVENT.presence, (event) => handler(event.payload));
}

export function onPartyInsights(handler: (insights: TrackInsight[]) => void): Promise<UnlistenFn> {
	return listen<TrackInsight[]>(PARTY_EVENT.insights, (event) => handler(event.payload));
}

export function onPartyNotice(handler: (notice: PartyNotice) => void): Promise<UnlistenFn> {
	return listen<PartyNotice>(PARTY_EVENT.notice, (event) => handler(event.payload));
}

export function onPartyWaveform(handler: (waveform: Waveform) => void): Promise<UnlistenFn> {
	return listen<Waveform>(PARTY_EVENT.waveform, (event) => handler(event.payload));
}

export function onPartyHistory(
	handler: (history: TrackHistoryEntry[]) => void
): Promise<UnlistenFn> {
	return listen<TrackHistoryEntry[]>(PARTY_EVENT.history, (event) => handler(event.payload));
}

export function onPartyProviderHealth(
	handler: (health: ProviderHealth) => void
): Promise<UnlistenFn> {
	return listen<ProviderHealth>(PARTY_EVENT.providers, (event) => handler(event.payload));
}

export const onPartyProviders = onPartyProviderHealth;

export function onPartyCollection(
	handler: (snapshot: CollectionSnapshot) => void
): Promise<UnlistenFn> {
	return listen<CollectionSnapshot>(PARTY_EVENT.collection, (event) => handler(event.payload));
}

export function onPartyCollectionProgress(
	handler: (summary: CollectionSummary) => void
): Promise<UnlistenFn> {
	return listen<CollectionSummary>(PARTY_EVENT.collectionProgress, (event) =>
		handler(event.payload)
	);
}

export function onPartyCollectionMetadata(
	handler: (delta: CollectionMetadataDelta) => void
): Promise<UnlistenFn> {
	return listen<CollectionMetadataDelta>(PARTY_EVENT.collectionMetadata, (event) =>
		handler(event.payload)
	);
}

export function onPartyNotifications(
	handler: (state: NotificationState) => void
): Promise<UnlistenFn> {
	return listen<NotificationState>(PARTY_EVENT.notifications, (event) => handler(event.payload));
}

export function onPartyNotificationToast(
	handler: (toast: NotificationToast) => void
): Promise<UnlistenFn> {
	return listen<NotificationToast>(PARTY_EVENT.notificationToast, (event) =>
		handler(event.payload)
	);
}

export function onPartyFollowedArtists(
	handler: (artists: FollowedArtist[]) => void
): Promise<UnlistenFn> {
	return listen<unknown>(PARTY_EVENT.followedArtists, (event) =>
		handler(normalizeFollowedArtists(event.payload))
	);
}

export interface PartyEventHandlers {
	onState?: (snapshot: PartySnapshot) => void;
	onPlayback?: (status: PlaybackStatus) => void;
	onRuntime?: (runtime: RuntimeStatus) => void;
	onPresence?: (presence: GuestPresence[]) => void;
	onInsights?: (insights: TrackInsight[]) => void;
	onNotice?: (notice: PartyNotice) => void;
	onWaveform?: (waveform: Waveform) => void;
	onHistory?: (history: TrackHistoryEntry[]) => void;
	onProviderHealth?: (health: ProviderHealth) => void;
	onCollection?: (snapshot: CollectionSnapshot) => void;
	onCollectionProgress?: (summary: CollectionSummary) => void;
	onCollectionMetadata?: (delta: CollectionMetadataDelta) => void;
	onNotifications?: (state: NotificationState) => void;
	onNotificationToast?: (toast: NotificationToast) => void;
	onFollowedArtists?: (artists: FollowedArtist[]) => void;
}

/**
 * Subscribes to every requested `party://` event and resolves with a cleanup
 * function that unlistens all of them. Rejects if any subscription fails.
 */
export async function subscribePartyEvents(handlers: PartyEventHandlers): Promise<() => void> {
	const unlisteners = await Promise.all([
		handlers.onState ? onPartyState(handlers.onState) : Promise.resolve(null),
		handlers.onPlayback ? onPartyPlayback(handlers.onPlayback) : Promise.resolve(null),
		handlers.onRuntime ? onPartyRuntime(handlers.onRuntime) : Promise.resolve(null),
		handlers.onPresence ? onPartyPresence(handlers.onPresence) : Promise.resolve(null),
		handlers.onInsights ? onPartyInsights(handlers.onInsights) : Promise.resolve(null),
		handlers.onNotice ? onPartyNotice(handlers.onNotice) : Promise.resolve(null),
		handlers.onWaveform ? onPartyWaveform(handlers.onWaveform) : Promise.resolve(null),
		handlers.onHistory ? onPartyHistory(handlers.onHistory) : Promise.resolve(null),
		handlers.onProviderHealth
			? onPartyProviderHealth(handlers.onProviderHealth)
			: Promise.resolve(null),
		handlers.onCollection ? onPartyCollection(handlers.onCollection) : Promise.resolve(null),
		handlers.onCollectionProgress
			? onPartyCollectionProgress(handlers.onCollectionProgress)
			: Promise.resolve(null),
		handlers.onCollectionMetadata
			? onPartyCollectionMetadata(handlers.onCollectionMetadata)
			: Promise.resolve(null),
		handlers.onNotifications
			? onPartyNotifications(handlers.onNotifications)
			: Promise.resolve(null),
		handlers.onNotificationToast
			? onPartyNotificationToast(handlers.onNotificationToast)
			: Promise.resolve(null),
		handlers.onFollowedArtists
			? onPartyFollowedArtists(handlers.onFollowedArtists)
			: Promise.resolve(null)
	]);
	const active = unlisteners.filter((unlisten): unlisten is UnlistenFn => unlisten !== null);
	return () => {
		for (const unlisten of active) {
			try {
				unlisten();
			} catch {
				// Listener already released.
			}
		}
	};
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/** Formats seconds as `m:ss` or `h:mm:ss`; returns an em dash when unknown. */
export function formatDuration(seconds: number | null | undefined): string {
	if (typeof seconds !== 'number' || !Number.isFinite(seconds)) return '—';
	return formatSharedDuration(Math.max(0, seconds));
}

/** Maps snapshot history entries (without persisted timestamps) to history rows. */
export function historyFromSnapshot(entries: HistoryEntry[] | undefined): TrackHistoryEntry[] {
	return (entries ?? []).map((entry, index) => ({
		id: `snapshot:${entry.playback_id}:${index}`,
		played_at_secs: 0,
		playback_id: entry.playback_id,
		round: entry.round,
		participant: entry.participant,
		display_name: entry.display_name,
		title: entry.title,
		provider: entry.provider,
		source_id: entry.source_id,
		artist: entry.artist ?? null,
		cached: Boolean(entry.cached),
		origin: entry.origin ?? null,
		outcome: 'completed' as const,
		liked: false,
		like_count: 0,
		skip_yes: null,
		skip_no: null,
		skip_eligible: null
	}));
}

/** Extracts a human-readable message from an unknown thrown value. */
export function errorMessage(error: unknown): string {
	if (typeof error === 'string') return error.trim() || 'Something went wrong.';
	if (error instanceof Error) return error.message.trim() || 'Something went wrong.';
	if (error && typeof error === 'object') {
		const record = error as { message?: unknown; error?: unknown };
		if (typeof record.message === 'string' && record.message.trim()) return record.message.trim();
		if (typeof record.error === 'string' && record.error.trim()) return record.error.trim();
	}
	try {
		const text = JSON.stringify(error);
		if (text && text !== '{}' && text !== 'null') return text;
	} catch {
		// Fall through to String().
	}
	return 'Something went wrong.';
}

/**
 * Builds the public invite URL for the active tunnel by combining the tunnel
 * origin with the `/join` path and the invite token fragment.
 */
export function publicInviteUrl(
	info: GuestServerInfo | null | undefined,
	tunnel: TunnelStatus | null | undefined
): string | null {
	if (!info || !tunnel || !tunnel.active || !tunnel.public_url) return null;
	const base = tunnel.public_url.replace(/\/+$/, '');
	const hashIndex = info.invite_url.indexOf('#');
	const fragment = hashIndex >= 0 ? info.invite_url.slice(hashIndex) : '';
	return `${base}/join${fragment}`;
}

function text(value: unknown, fallback = ''): string {
	if (typeof value === 'string' && value.trim()) return value.trim();
	if (typeof value === 'number' && Number.isFinite(value)) return String(value);
	return fallback;
}

function humanize(value: string): string {
	return value
		.replaceAll('_', ' ')
		.replaceAll('-', ' ')
		.replace(/\b\w/g, (letter) => letter.toUpperCase());
}

/** Turns an audit event into a short, readable line for the diagnostics list. */
export function auditSummary(event: AuditEntry['event']): string {
	const type = typeof event?.type === 'string' ? event.type : '';
	switch (type) {
		case 'join_requested':
			return `Join requested by ${text(event.participant, 'a guest')}`;
		case 'join_admitted':
			return `Guest admitted: ${text(event.participant, 'guest')}`;
		case 'join_rejected':
			return `Join request declined: ${text(event.participant, 'guest')}`;
		case 'proposal_submitted':
			return `Track added to the queue by ${text(event.participant, 'a guest')}`;
		case 'proposal_removed':
			return `Queued track removed by host (${text(event.participant, 'guest')})`;
		case 'vote_opened':
			return `Skip vote opened · ${text(event.eligible_voters, '?')} eligible`;
		case 'vote_cast': {
			const choice = text(event.choice, 'vote').toLowerCase();
			return `Skip vote ballot cast: ${choice === 'yes' ? 'Yes' : choice === 'no' ? 'No' : humanize(choice)}`;
		}
		case 'vote_resolved': {
			const outcome = text(event.outcome, 'resolved').toLowerCase();
			return `Skip vote ${outcome}`;
		}
		case 'motion_expired':
			return 'Skip vote expired';
		case 'host_override': {
			const action = event.action as { type?: unknown } | undefined;
			const kind = text(action?.type, 'action');
			if (kind === 'skip_current' || kind === 'host_skip') return 'Host skipped the current track';
			return `Host action: ${humanize(kind)}`;
		}
		case 'party_started':
			return 'Party started';
		case 'party_stopped':
			return 'Party stopped';
		case 'participant_kicked':
			return `Guest removed: ${text(event.participant, 'guest')}`;
		case 'join_policy_changed':
			return `Join policy set to ${humanize(text(event.policy, 'updated'))}`;
		case 'auto_fill_added': {
			const title = text(event.title, 'a track');
			const artist = text(event.artist);
			return `Auto-filled the empty queue with ${title}${artist ? ` by ${artist}` : ''}`;
		}
		case 'auto_fill_removed': {
			const reason = text(event.reason);
			return reason
				? `Auto-filled track removed (${humanize(reason)})`
				: 'Auto-filled track removed';
		}
		case 'host_identity_changed':
		case 'host_renamed':
		case 'host_label_changed': {
			const name = text(event.host_name, text(event.display_name, 'Host'));
			const label = text(event.host_label);
			return label ? `Host identity updated: ${name} · ${label}` : `Host identity updated: ${name}`;
		}
		case 'queue_empty':
			return 'Queue became empty';
		default:
			return type ? humanize(type) : 'Event';
	}
}

// ---------------------------------------------------------------------------
// Spec 016 guest audio fetch relay (host-only commands and privacy DTOs)
// ---------------------------------------------------------------------------

export type RelayFamily = 'ipv4' | 'ipv6';
export type RelayConsentState = 'none' | 'prompted' | 'accepted' | 'declined' | 'revoked';
export type RelayCapabilityMode = 'unknown' | 'browser' | 'native_helper' | 'unavailable';

export interface RelayMasterDetection {
	ipv4: boolean;
	ipv6: boolean;
	last_error: string | null;
}

export interface RelayQueueStats {
	active_jobs: number;
	bytes_relayed: number;
	failures: number;
}

export interface RelayLaneView {
	participant: string;
	display_name: string;
	family: RelayFamily;
	consent: RelayConsentState;
	throughput_kbps: number;
	rtt_ms: number;
	probe_ok: boolean;
	eligible: boolean;
	prompt_eligible: boolean;
	capability_mode: RelayCapabilityMode;
	active_jobs: number;
	bytes_relayed: number;
	failures: number;
	paused: boolean;
	hidden: boolean;
	metered: boolean;
	low_battery: boolean;
	last_heartbeat_secs: number;
}

export interface RelayStateDto {
	enabled: boolean;
	phase0_approved: boolean;
	party_instance_id: string;
	min_throughput_kbps: number;
	master_detection: RelayMasterDetection;
	devices: RelayLaneView[];
	queue_stats: RelayQueueStats;
}

export const getRelayState = () => invoke<RelayStateDto>('get_relay_state');
export const setRelayEnabled = (enabled: boolean) =>
	invoke<RelayStateDto>('set_relay_enabled', { enabled });
