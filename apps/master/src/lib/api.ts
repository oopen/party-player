import { invoke, Channel } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { normalizeSuggestions } from './discovery';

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
}

export type AutoDjProfile = 'off' | 'smooth' | 'smart';

export type NotificationCategory = 'guest_presence' | 'skip_votes' | 'likes';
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
}

export interface AppSettings {
	auto_dj_profile: AutoDjProfile;
	reccobeats_enabled: boolean;
	allow_audio_upload: boolean;
	search_duration_filter_enabled?: boolean;
	search_duration_filter_minutes?: number;
	/** Older persisted settings may omit this; callers default to all enabled. */
	notifications?: NotificationPreferences;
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

export interface SearchSuggestion {
	kind: 'artist' | 'query';
	text: string;
	artist?: string | null;
	provider?: string | null;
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

export type CollectionAnalysisState = 'pending' | 'analyzing' | 'done' | 'failed';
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
}

export interface CollectionSnapshot {
	folders: CollectionFolder[];
	tracks: CollectionTrack[];
	pending_count: number;
	analyzing_count: number;
}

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
	return normalizeSuggestions(response);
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
export const reanalyzeCollection = (sourceIds: string[] | null = null) =>
	invoke<CollectionSnapshot>('reanalyze_collection', { sourceIds });
export const getProviderHealth = () => invoke<ProviderHealth>('get_provider_health');
export const checkProviderHealth = () => invoke<ProviderHealth>('check_provider_health');
export const setAutoDjProfile = (profile: AutoDjProfile) =>
	invoke<AppSettings>('set_auto_dj_profile', { profile });
export const setReccobeatsEnabled = (enabled: boolean) =>
	invoke<AppSettings>('set_reccobeats_enabled', { enabled });
export const setSearchDurationFilter = (enabled: boolean, minutes: number) =>
	invoke<AppSettings>('set_search_duration_filter', { enabled, minutes });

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
	notifications: 'party://notifications',
	notificationToast: 'party://notification-toast'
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
	onNotifications?: (state: NotificationState) => void;
	onNotificationToast?: (toast: NotificationToast) => void;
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
		handlers.onNotifications
			? onPartyNotifications(handlers.onNotifications)
			: Promise.resolve(null),
		handlers.onNotificationToast
			? onPartyNotificationToast(handlers.onNotificationToast)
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
	if (seconds == null || !Number.isFinite(seconds)) return '—';
	const total = Math.max(0, Math.floor(seconds));
	const hours = Math.floor(total / 3600);
	const minutes = Math.floor((total % 3600) / 60);
	const secs = total % 60;
	return hours > 0
		? `${hours}:${String(minutes).padStart(2, '0')}:${String(secs).padStart(2, '0')}`
		: `${minutes}:${String(secs).padStart(2, '0')}`;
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
		default:
			return type ? humanize(type) : 'Event';
	}
}
