<script lang="ts">
	import { onMount, tick } from 'svelte';
	import type { Component } from 'svelte';
	import {
		Activity,
		Award,
		BatteryCharging,
		Bell,
		BellOff,
		Captions,
		Check,
		ChevronDown,
		CircleCheck,
		Clock3,
		Copy,
		Database,
		Download,
		Eraser,
		ExternalLink,
		FileDown,
		FileUp,
		FolderOpen,
		FolderPlus,
		FolderSearch,
		GitBranch,
		Globe,
		HandHeart,
		HardDrive,
		Heart,
		History as HistoryIcon,
		KeyRound,
		Library,
		ListMusic,
		LoaderCircle,
		Maximize2,
		Monitor,
		Pause,
		Play,
		PlugZap,
		Plus,
		Power,
		PowerOff,
		QrCode,
		Radio,
		RefreshCw,
		RotateCcw,
		RotateCw,
		Save,
		ScrollText,
		Search,
		Settings,
		Share2,
		ShieldCheck,
		ShieldOff,
		SkipForward,
		Sparkles,
		Square,
		Star,
		Tag,
		Trash2,
		TriangleExclamationPoint,
		UserMinus,
		UserRound,
		Users,
		Volume2,
		VolumeX,
		WandSparkles,
		Wifi,
		X,
		type LucideIcon
	} from '@lucide/svelte';
	import {
		addCollectionFolder,
		analyzeTrackNow,
		approveJoin,
		auditSummary,
		checkForUpdate,
		checkProviderHealth,
		clearCache,
		clearNotifications,
		downloadAndInstallAndroidUpdate,
		errorMessage,
		exportLibrary,
		formatDuration,
		getAppInfo,
		getCollection,
		getCollectionFilterOptions,
		getCurrentWaveform,
		getFollowedArtists,
		getHistory,
		getLyrics,
		getNotifications,
		getPlaybackStatus,
		getPowerStatus,
		getPresence,
		getProviderHealth,
		getRuntimeStatus,
		getSettings,
		getSnapshot,
		getStorageStats,
		getSupportPromptState,
		getTrackInsights,
		getTransitionOptions,
		getUpdateState,
		importLibrary,
		installSelfUpdate,
		isUnsupportedCommandError,
		historyFromSnapshot,
		hostAddTrack,
		kickParticipant,
		makeQrSvg,
		markAllNotificationsRead,
		markNotificationRead,
		markUpdateInstallStarted,
		moderateSkipCurrent,
		openKioskWindow,
		openUpdateUrl,
		pausePlayback,
		pickCollectionFolders,
		publicInviteUrl,
		queryCollection,
		rejectJoin,
		recordSupportPromptShown,
		refreshFollowedArtists,
		removeCollectionFolder,
		removePendingProposal,
		requestSkipVote,
		rescanCollectionFolder,
		resetPreferredPort,
		resolveMusicQuality,
		resolveMusicUrl,
		takeSharedUrl,
		openExternalUrl as openMediaExternalUrl,
		resumePlayback,
		revokeGuestSessions,
		rotateInviteToken,
		searchMusicPage,
		searchMusicSuggestions,
		seekPlayback,
		setAutoDjProfile,
		setMixMode,
		setAutoFillEnabled,
		setFollowedArtist,
		setHostIdentity,
		setJoinPolicy,
		setNotificationPreferences,
		setPauseAnalysisOnBattery,
		setTagReadingPaused,
		requestAutoFill,
		setPlaybackVolume,
		setReccobeatsEnabled,
		setSearchDurationFilter,
		setSupportPromptOptOut,
		setTransitionOverride,
		setUpdateBannerDismissed,
		snoozeSupportPrompt,
		startNewRoom,
		startParty,
		stopCollectionBackgroundAnalysis,
		stopParty,
		stopTagReading,
		subscribePartyEvents,
		takeUpdateInstalledNotification,
		toggleCurrentLike,
		toggleTrackLike,
		type AppInfo,
		type AppSettings,
		type AutoDjProfile,
		type AutoDjMixMode,
		type CacheClearScope,
		type CollectionFilterOptions,
		type CollectionFolder,
		type CollectionMetadataDelta,
		type CollectionQuery,
		type CollectionQuerySort,
		type CollectionSnapshot,
		type CollectionSummary,
		type CollectionTrack,
		type FollowedArtist,
		type GuestInviteView,
		type GuestPresence,
		type HistoryOutcome,
		type JoinPolicy,
		type MemberView,
		type MusicSearchResult,
		type SearchSource,
		type NotificationEntry,
		type NotificationPreferences,
		type NotificationState,
		type PartySnapshot,
		type PendingProposalView,
		type PlaybackStatus,
		type ProviderHealth,
		type QualityInfo,
		type QualityItemRequest,
		type RuntimeStatus,
		type SearchSuggestion,
		type SkipView,
		type SupportPromptState,
		type TrackHistoryEntry,
		type TrackInsight,
		type TrackLyrics,
		type TransitionOptions,
		type UpdateEvent,
		type UpdateState,
		type UpdateStatus,
		type Waveform as WaveformData
	} from '../lib/api';
	import appLogoUrl from '../lib/assets/app-logo.svg';
	import {
		formatLastSeen,
		groupQueueByRound,
		detectMediaUrl,
		searchResultVisibility
	} from '@party-player/shared';
	import { QualityBadge } from '@party-player/ui';
	import { EYEBROW, ICON_TILE, buttonClass, clamp01 } from '../lib/ui';
	import { toasts } from '../lib/toast.svelte';
	import { t, type MessageKey } from '../lib/i18n';
	import { canDisplaySupportPrompt, formatSupportDate } from '../lib/funding';
	import {
		CACHE_CLEAR_SCOPES,
		COLLECTION_PAGE_SIZE,
		HOST_NAME_MAX_CHARS,
		analysisPowerStatusCode,
		artistSuggestionProviders,
		autoFillPendingProposal,
		localTrackQuality,
		isCollectionPlaybackActive,
		collectionActivityState,
		collectionFolderScanPercent,
		collectionFolderScanState,
		collectionFolderStorageLabel,
		collectionTagOptions,
		collectionTrackSearchText,
		effectiveYearRange,
		formatByteSize,
		mergeArtistSuggestions,
		mergeCollectionPageItems,
		mergeCollectionSnapshot,
		mergeCollectionSummary,
		mergeCollectionTrackUpdates,
		mergeSortedFilterOptions,
		advanceCollectionRevision,
		isStaleCollectionRevision,
		normalizeCollectionTrack,
		normalizePowerState,
		parseCollectionYear,
		queryCollectionFallback,
		resolveHostDisplayName,
		searchSuggestionPreview,
		resolveHostLabel,
		trackFormatLabel,
		trackLikeCount,
		trackLiked,
		trackYear,
		validateHostNameInput,
		type CollectionFilterValues,
		type NormalizedPowerState,
		type NormalizedStorageStats
	} from '../lib/library';
	import {
		bestQualityForResult,
		cleanArtist,
		cleanText,
		deriveQueueState,
		deriveResultQueueState,
		groupSearchResultRows,
		isCursorExpiredError,
		mergeSearchResultPages,
		normalizeArtistFilter,
		resultBadgeState,
		resultIdentity,
		resultKey,
		resultMatchesProvider,
		resultSources,
		selectSourceForResult,
		structuredErrorCode,
		trackKey,
		type QueueButtonState
	} from '../lib/discovery';
	import AnalysisProgress from '../lib/components/AnalysisProgress.svelte';
	import ArtistIcon from '../lib/components/ArtistIcon.svelte';
	import ArtistLink from '../lib/components/ArtistLink.svelte';
	import Avatar from '../lib/components/Avatar.svelte';
	import CollectionActivityBar from '../lib/components/CollectionActivityBar.svelte';
	import ConfirmDialog from '../lib/components/ConfirmDialog.svelte';
	import InviteCard from '../lib/components/InviteCard.svelte';
	import NowPlayingBackdrop from '../lib/components/NowPlayingBackdrop.svelte';
	import RelayPanel from '../lib/components/RelayPanel.svelte';
	import SearchAlbumHeading from '../lib/components/SearchAlbumHeading.svelte';
	import SearchArtistChip from '../lib/components/SearchArtistChip.svelte';
	import SearchQualityBadge from '../lib/components/SearchQualityBadge.svelte';
	import SearchSourceBadges from '../lib/components/SearchSourceBadges.svelte';
	import SupportPrompt from '../lib/components/SupportPrompt.svelte';
	import Toasts from '../lib/components/Toasts.svelte';
	import TrackStatusBadges from '../lib/components/TrackStatusBadges.svelte';
	import TrackThumb from '../lib/components/TrackThumb.svelte';
	import UpdateBanner from '../lib/components/UpdateBanner.svelte';
	import VolumeControl from '../lib/components/VolumeControl.svelte';
	import Waveform from '../lib/components/Waveform.svelte';

	type LazyComponent = Component<any>;
	let TransitionSheetLazy = $state<LazyComponent | null>(null);
	let transitionSheetLoadFailed = $state(false);
	let NotificationCenterLazy = $state<LazyComponent | null>(null);
	let notificationCenterLoadFailed = $state(false);
	let SupportPageLazy = $state<LazyComponent | null>(null);
	let supportPageLoadFailed = $state(false);
	let ContributorsPageLazy = $state<LazyComponent | null>(null);
	let contributorsPageLoadFailed = $state(false);

	type AudioState = 'playing' | 'paused' | 'loading' | 'idle';
	type Workspace =
		'search' | 'sounds' | 'history' | 'share' | 'salon' | 'support' | 'contributors' | 'settings';
	type ProviderFilter = 'all' | 'youtube' | 'soundcloud';
	type CollectionOriginFilter = 'all' | 'cache' | 'folder';
	type CollectionSort = CollectionQuerySort;
	type CollectionFilterKey =
		| 'query'
		| 'liked'
		| 'origin'
		| 'style'
		| 'artist'
		| 'album'
		| 'genre'
		| 'year'
		| 'format'
		| 'sort';
	type SearchSuggestionItem =
		| { kind: 'collection'; key: string; track: CollectionTrack }
		| { kind: 'artist'; key: string; suggestion: SearchSuggestion }
		| { kind: 'query'; key: string; suggestion: SearchSuggestion };
	type QualityUiStatus = 'loading' | 'resolved' | 'unavailable' | 'unsupported';
	type ShareMobileTab = 'invite' | 'tv';
	type RuntimeAction = 'start' | 'stop' | 'restart' | 'new-room';
	type ConfirmRuntimeAction = 'stop' | 'restart' | 'new-room';
	type HostAccessAction = 'rotate' | 'revoke';
	type NotificationCategoryKey = 'guest_presence' | 'skip_votes' | 'likes' | 'queue';

	interface QrState {
		url: string;
		svg: string | null;
		error: string | null;
	}

	interface PresenceRow {
		member: MemberView;
		isHost: boolean;
		online: boolean;
		lastSeen: number | null;
		statusLabel: string;
	}

	interface TransitionChipView {
		text: string;
		state: 'Ready' | 'Planned' | 'Manual' | 'Fallback' | null;
		tone: string;
		pending: boolean;
		title: string;
	}

	const NAV_ITEMS: { id: Workspace; label: string; icon: LucideIcon; mobile?: boolean }[] = [
		{ id: 'search', label: 'Search', icon: Search },
		{ id: 'sounds', label: 'Sounds', icon: Library },
		{ id: 'history', label: 'History', icon: HistoryIcon },
		{ id: 'share', label: 'Share', icon: Share2 },
		{ id: 'salon', label: 'Room', icon: Users },
		{ id: 'support', label: t('nav.support'), icon: HandHeart },
		{ id: 'contributors', label: t('nav.contributors'), icon: Award, mobile: false },
		{ id: 'settings', label: 'Settings', icon: Settings }
	];
	const MOBILE_NAV_ITEMS = NAV_ITEMS.filter((item) => item.mobile !== false);

	const COLLECTION_ORIGINS: { value: CollectionOriginFilter; label: string }[] = [
		{ value: 'all', label: 'All sources' },
		{ value: 'cache', label: 'Cached music' },
		{ value: 'folder', label: 'Local folders' }
	];

	const COLLECTION_SORTS: { value: CollectionSort; label: string }[] = [
		{ value: 'title', label: 'Title A–Z' },
		{ value: 'artist', label: 'Artist A–Z' },
		{ value: 'album', label: 'Album A–Z' },
		{ value: 'duration', label: 'Duration (longest)' },
		{ value: 'bpm', label: 'BPM (low to high)' },
		{ value: 'year', label: 'Year (newest)' },
		{ value: 'recent', label: 'Recently added' },
		{ value: 'likes', label: 'Likes (most liked)' }
	];

	const COLLECTION_STAGE_LABELS: Record<string, string> = {
		decoding: 'decoding',
		dsp: 'measuring loudness',
		rhythm: 'detecting beats',
		style: 'classifying style',
		metadata: 'enriching metadata',
		done: 'finishing'
	};

	const POLICIES: { value: JoinPolicy; label: string; hint: string }[] = [
		{
			value: 'open',
			label: 'Open',
			hint: 'Open lets guests join and queue immediately.'
		},
		{
			value: 'approval_required',
			label: 'Approval required',
			hint: 'New guests wait in Pending joins above until you approve them.'
		},
		{
			value: 'closed',
			label: 'Closed',
			hint: 'No new guests can join until you pick another rule.'
		}
	];

	const PROVIDERS: { value: ProviderFilter; label: string }[] = [
		{ value: 'all', label: 'All' },
		{ value: 'youtube', label: 'YouTube' },
		{ value: 'soundcloud', label: 'SoundCloud' }
	];

	const SHARE_TABS: { id: ShareMobileTab; label: string }[] = [
		{ id: 'invite', label: 'Invite' },
		{ id: 'tv', label: 'TV screen' }
	];

	const DEFAULT_NOTIFICATION_PREFERENCES: NotificationPreferences = {
		master_muted: false,
		guest_presence: true,
		skip_votes: true,
		likes: true,
		queue: true
	};

	const CACHE_SCOPE_LABEL_KEYS = {
		audio: 'settings.storage.scope.audio',
		thumbnails: 'settings.storage.scope.thumbnails',
		lyrics: 'settings.storage.scope.lyrics',
		models: 'settings.storage.scope.models',
		analyses: 'settings.storage.scope.analyses',
		waveforms: 'settings.storage.scope.waveforms',
		inference_cache: 'settings.storage.scope.inference_cache',
		all_derived: 'settings.storage.scope.all_derived'
	} as const satisfies Record<CacheClearScope, MessageKey>;

	const CACHE_SCOPE_HINT_KEYS = {
		audio: 'settings.storage.scopeHint.audio',
		thumbnails: 'settings.storage.scopeHint.thumbnails',
		lyrics: 'settings.storage.scopeHint.lyrics',
		models: 'settings.storage.scopeHint.models',
		analyses: 'settings.storage.scopeHint.analyses',
		waveforms: 'settings.storage.scopeHint.waveforms',
		inference_cache: 'settings.storage.scopeHint.inference_cache',
		all_derived: 'settings.storage.scopeHint.all_derived'
	} as const satisfies Record<CacheClearScope, MessageKey>;

	const NOTIFICATION_CATEGORY_OPTIONS: {
		key: NotificationCategoryKey;
		label: string;
		description: string;
	}[] = [
		{
			key: 'guest_presence',
			label: 'Guests & presence',
			description:
				'Join requests and presence activity. Only actionable join requests show a toast; history keeps the rest.'
		},
		{
			key: 'skip_votes',
			label: 'Skip votes',
			description:
				'Skip votes and outcomes. Every opened vote shows a toast; results stay in history.'
		},
		{
			key: 'likes',
			label: 'Likes',
			description: 'Track likes and unlikes stay in the durable notification history.'
		},
		{
			key: 'queue',
			label: t('notifications.queue.label'),
			description: t('notifications.queue.description')
		}
	];

	// -----------------------------------------------------------------------
	// State
	// -----------------------------------------------------------------------

	let snapshot = $state<PartySnapshot | null>(null);
	let runtime = $state<RuntimeStatus | null>(null);
	let playback = $state<PlaybackStatus | null>(null);
	let appInfo = $state<AppInfo | null>(null);
	let appSettings = $state<AppSettings | null>(null);
	let settingsBusy = $state(false);
	let lastAutoDjEnabledProfile = $state<'smooth' | 'smart'>('smart');
	let hostNameDraft = $state('Host');
	let hostIdentityBusy = $state(false);
	let hostIdentityError = $state<string | null>(null);
	let hostIdentityDirty = $state(false);
	let powerStatus = $state<NormalizedPowerState | null>(null);
	let powerStatusLoading = $state(false);
	let pauseOnBatteryBusy = $state(false);
	let autoFillBusy = $state(false);
	let autoFillRequestBusy = $state(false);
	let storageStats = $state<NormalizedStorageStats | null>(null);
	let storageLoading = $state(false);
	let storageError = $state<string | null>(null);
	let storageSupported = $state<boolean | null>(null);
	let storageClearBusy = $state<CacheClearScope | null>(null);
	let storageExportBusy = $state(false);
	let storageImportBusy = $state(false);
	let storageExportIncludePaths = $state(false);
	let confirmClearScope = $state<CacheClearScope | null>(null);
	let confirmImportMode = $state<'merge' | 'replace' | null>(null);
	let booted = $state(false);
	let booting = $state(true);
	let bootError = $state<string | null>(null);

	let workspace = $state<Workspace>('search');
	let shareMobileTab = $state<ShareMobileTab>('invite');
	let mobileQueueOpen = $state(false);
	let mobileQueueCloseEl = $state<HTMLButtonElement | null>(null);
	let isDesktop = $state(typeof window !== 'undefined' ? window.innerWidth >= 1024 : true);
	// Accordion state is initialized once from the initial viewport and then owned by the user.
	let audioOpen = $state(typeof window !== 'undefined' ? window.innerWidth >= 1024 : true);
	let auditOpen = $state(typeof window !== 'undefined' ? window.innerWidth >= 1024 : true);
	let runtimeOpen = $state(typeof window !== 'undefined' ? window.innerWidth >= 1024 : true);
	let runtimePanelEl = $state<HTMLElement | null>(null);
	let expandedOpen = $state(false);
	let expandedCloseEl = $state<HTMLButtonElement | null>(null);
	let expandedDialogEl = $state<HTMLDivElement | null>(null);
	let expandedReturnFocus: HTMLElement | null = null;
	let expandedHistoryPushed = false;
	let pendingHistoryBack = false;
	const NOW_PLAYING_HISTORY_KEY = 'ppOverlay';
	let transitionSheetOpen = $state(false);
	let transitionOptions = $state<TransitionOptions | null>(null);
	let transitionOptionsLoading = $state(false);
	let transitionOptionsError = $state<string | null>(null);
	let transitionSaving = $state<string | null>(null);
	let transitionReturnFocus: HTMLElement | null = null;
	let transitionSheetSeq = 0;
	let lyrics = $state<TrackLyrics | null>(null);
	let lyricsLoading = $state(false);
	let lyricsError = $state<string | null>(null);
	let lyricsTrackKey = $state<string | null>(null);
	let lyricsExpanded = $state(typeof window !== 'undefined' ? window.innerWidth >= 640 : true);
	let lyricsSeq = 0;
	let lyricsPanelEl = $state<HTMLElement | null>(null);
	let lyricsListEl = $state<HTMLDivElement | null>(null);
	let lyricsAutoFollow = $state(true);
	let lyricsManualScrollTimer: ReturnType<typeof setTimeout> | undefined;
	const LYRICS_AUTO_FOLLOW_RESUME_MS = 2000;
	let confirmRuntimeAction = $state<ConfirmRuntimeAction | null>(null);
	let confirmHostAccessAction = $state<HostAccessAction | null>(null);
	let hostActionBusy = $state<'rotate' | 'revoke' | 'reset-port' | null>(null);
	let confirmModerateSkip = $state(false);
	let notifications = $state<NotificationState>({ items: [], unread_count: 0 });
	let notificationCenterOpen = $state(false);
	let notificationActionBusy = $state<string | null>(null);
	let notificationReturnFocus: HTMLElement | null = null;
	let notificationBellEl = $state<HTMLButtonElement | null>(null);
	let volumeMenuOpen = $state(false);
	let liveMessage = $state('Party Player ready');
	let audioBusy = $state(false);
	let skipBusy = $state(false);
	let moderateBusy = $state(false);
	let likeBusy = $state(false);
	let actionBusy = $state(false);
	let runtimeBusy = $state<RuntimeAction | null>(null);
	let removingProposalId = $state<string | null>(null);
	let seekBusy = $state(false);
	let seekSeq = 0;
	let waveform = $state<WaveformData | null>(null);
	let waveformTimer: ReturnType<typeof setInterval> | undefined;
	let showLanInvite = $state(false);
	let previousPublicUrl: string | null = null;
	let lastPlaybackError = $state<string | null>(null);
	let playbackErrorDismissed = $state(false);
	let browserOnline = $state(typeof navigator !== 'undefined' ? navigator.onLine : true);

	// Support pages and optional reminders (spec 025, Master only)
	let supportPromptState = $state<SupportPromptState | null>(null);
	let supportPromptLoaded = $state(false);
	let supportPromptDismissedSession = $state(false);
	let supportPromptBusy = $state(false);
	let supportPromptRecordedKey: string | null = null;
	let supportPromptRecordInFlight = false;
	let supportRefreshTimer: ReturnType<typeof setTimeout> | undefined;
	let supportRefreshInFlight = false;
	let supportRefreshLastAt = 0;
	let supportIdleInitialized = false;
	let supportWasIdle = false;
	let supportOptOutBusy = $state(false);
	let supportOptOutError = $state<string | null>(null);
	let supportReturnWorkspace = $state<Workspace>('search');
	let documentVisible = $state(typeof document !== 'undefined' ? !document.hidden : true);

	// Persisted playback history (across sessions) + search
	let history = $state<TrackHistoryEntry[]>([]);
	let historyQuery = $state('');
	let historyInputEl = $state<HTMLInputElement | null>(null);

	// Sounds / local collection library
	let collection = $state<CollectionSnapshot | null>(null);
	let collectionLoading = $state(true);
	let collectionError = $state<string | null>(null);
	let collectionQuery = $state('');
	let collectionOrigin = $state('all');
	let collectionStyle = $state('all');
	let collectionArtist = $state('all');
	let collectionAlbum = $state('all');
	let collectionGenre = $state('all');
	let collectionFormat = $state('all');
	let collectionYearFrom = $state('');
	let collectionYearTo = $state('');
	let collectionLikedOnly = $state(false);
	let collectionSort = $state<CollectionSort>('title');
	let collectionServerSupported = $state<boolean | null>(null);
	let collectionServerLoading = $state(false);
	let collectionServerLoadingMore = $state(false);
	let collectionServerError = $state<string | null>(null);
	let collectionPageItems = $state<CollectionTrack[]>([]);
	let collectionPageTotal = $state(0);
	let collectionPageHasMore = $state(false);
	let collectionPageRevision = $state<number | null>(null);
	let collectionPageLoaded = $state(false);
	let collectionServerFilterOptions = $state<CollectionFilterOptions | null>(null);
	let collectionFallbackLimit = $state(COLLECTION_PAGE_SIZE);
	let collectionLikeBusyKey = $state<string | null>(null);
	let collectionQuerySeq = 0;
	let collectionQueryTimer: ReturnType<typeof setTimeout> | undefined;
	let collectionRefreshTimer: ReturnType<typeof setTimeout> | undefined;
	let collectionMetadataFlushTimer: ReturnType<typeof setTimeout> | undefined;
	let collectionProgress = $state<CollectionSummary | null>(null);
	let deferredCollectionProgress: CollectionSummary | null = null;
	let collectionEventRevision = 0;
	let pendingCollectionMetadataTracks = new Map<
		string,
		{ track: CollectionTrack; revision: number }
	>();
	let collectionManualPath = $state('');
	let collectionPathOpen = $state(false);
	let collectionPickBusy = $state(false);
	let collectionPickError = $state<string | null>(null);
	let collectionAddPathBusy = $state(false);
	let tagReadingState = $state<'running' | 'paused' | 'stopped'>('running');
	let tagReadingBusy = $state(false);
	let backgroundAnalysisStopBusy = $state(false);
	let collectionFolderBusyId = $state<string | null>(null);
	let confirmRemoveFolder = $state<CollectionFolder | null>(null);
	let removeFolderBusy = $state(false);
	let collectionFoldersOpen = $state(false);
	let collectionFoldersDialogEl = $state<HTMLDivElement | null>(null);
	let collectionFoldersCloseEl = $state<HTMLButtonElement | null>(null);
	let collectionFoldersTriggerEl = $state<HTMLButtonElement | null>(null);

	// Provider health (YouTube 403 fallback etc.)
	let providerHealth = $state<ProviderHealth | null>(null);
	let providerHealthCheckBusy = $state(false);
	let providerHealthDismissed = $state(false);
	let providerForcedByHealth = $state(false);

	// Unique search input + Search workspace state
	let query = $state('');
	let submittedQuery = $state('');
	let submittedArtist = $state<string | null>(null);
	let artistFilter = $state<string | null>(null);
	let artistFilterMeta = $state<{ provider: string | null; icon_url: string | null } | null>(null);
	let results = $state<MusicSearchResult[]>([]);
	let nextCursor = $state<string | null>(null);
	let searched = $state(false);
	let searching = $state(false);
	let loadingMore = $state(false);
	let loadMoreError = $state<string | null>(null);
	let searchError = $state<string | null>(null);
	let urlResolving = $state(false);
	let sharedUrlBusy = $state(false);
	let searchLoadMorePaused = $state(false);
	let searchRefreshedNotice = $state(false);
	let searchLiveMessage = $state('');
	let artistFilterLiveMessage = $state('');
	let qualityLiveMessage = $state('');
	let searchSentinelEl = $state<HTMLElement | null>(null);
	const DEFAULT_SEARCH_DURATION_MINUTES = 8;
	const MAX_SEARCH_DURATION_MINUTES = 240;
	const SEARCH_PAGE_SIZE = 12;
	const MAX_EMPTY_SEARCH_PAGES_PER_LOAD = 5;
	const LOAD_MORE_SCROLL_THRESHOLD = 280;
	const LOAD_MORE_MIN_INTERVAL_MS = 350;
	let loadMoreRaf: number | null = null;
	let loadMoreTimer: ReturnType<typeof setTimeout> | undefined;
	let lastLoadMoreAt = 0;
	let seenSearchCursors = new Set<string>();
	let searchAutoFillQueued = false;
	let cursorRestartAttempted = false;
	let providerFilter = $state<ProviderFilter>('all');
	let suggestions = $state<SearchSuggestion[]>([]);
	let activeSuggestion = $state(-1);
	let suggestionsOpen = $state(false);
	let searchPreviewBase = $state<string | null>(null);
	let searchFocused = $state(false);
	let followedArtists = $state<FollowedArtist[]>([]);
	let followedArtistsLoading = $state(false);
	let followedArtistsRefreshing = $state(false);
	let followedArtistBusy = $state<string | null>(null);
	let followedArtistsError = $state<string | null>(null);
	let searchHistory = $state<string[]>([]);
	let knownDurations = $state<Record<string, number>>({});
	let submittingKey = $state<string | null>(null);
	let collapsedAlbumKeys = $state<Set<string>>(new Set());
	let selectedSourceKeys = $state<Record<string, string>>({});
	let suggestTimer: ReturnType<typeof setTimeout> | undefined;
	let suggestSeq = 0;
	let searchSeq = 0;
	let searchInputEl = $state<HTMLInputElement | null>(null);
	let searchWrapEl = $state<HTMLDivElement | null>(null);
	let mainEl = $state<HTMLElement | null>(null);

	// Lazy quality resolution (visible rows only, debounced batches <= 20, shared cache)
	let qualityCache = $state<Record<string, QualityInfo>>({});
	let qualityStates = $state<Record<string, QualityUiStatus>>({});
	const QUALITY_BATCH_SIZE = 20;
	const QUALITY_DEBOUNCE_MS = 120;
	const QUALITY_PROVIDERS = new Set(['youtube', 'soundcloud', 'local']);
	const qualityQueue: QualityItemRequest[] = [];
	const qualityQueuedKeys = new Set<string>();
	const qualityInFlightKeys = new Set<string>();
	const qualityNodeItems = new WeakMap<Element, MusicSearchResult>();
	let qualityFlushTimer: ReturnType<typeof setTimeout> | undefined;
	let qualityFlushing = false;
	let qualityObserver: IntersectionObserver | null = null;

	// Per-track analysis/cache/transition insights (keyed provider:source_id)
	let trackInsights = $state<Record<string, TrackInsight>>({});
	let analysisRetryKeys = $state<Set<string>>(new Set());

	// Room presence + moderation
	let presence = $state<GuestPresence[]>([]);
	let presenceAvailable = $state(true);
	let confirmKick = $state<MemberView | null>(null);
	let kickBusy = $state(false);

	// TV screen / fallback invite QR codes (generated via makeQrSvg)
	let lanScreenQr = $state<QrState | null>(null);
	let publicScreenQr = $state<QrState | null>(null);
	let lanQrRequestedUrl: string | null = null;
	let publicQrRequestedUrl: string | null = null;
	let publicInviteQr = $state<QrState | null>(null);
	let publicInviteQrRequestedUrl: string | null = null;

	// Volume, playback anchors, misc
	const VOLUME_THROTTLE_MS = 40;
	let volume = $state(1);
	let lastVolume = $state(0.7);
	let volumeDirty = $state(false);
	let volumeTimer: ReturnType<typeof setTimeout> | undefined;
	let volumeCommitSeq = 0;
	let volumeInFlight = false;
	let volumeQueued = false;
	let volumeFinalPending = false;
	let volumeLastSentAt = 0;
	let volumeLastSentTarget = -1;
	let volumeErrorShownForGesture = false;

	let awaitingAudio = $state(false);
	let awaitTimer: ReturnType<typeof setTimeout> | undefined;
	let lastTrackId: string | null = null;

	let clockNow = $state(Date.now());
	let anchorPos = $state<number | null>(null);
	let anchorAt = 0;
	let anchorRunning = $state(false);

	let polling = false;
	let disposed = false;
	let unlistenEvents: (() => void) | null = null;

	// App release checks and self-update state
	const UPDATE_STATE_KEY = 'party-player.update-status';
	const UPDATE_LAST_CHECK_KEY = 'party-player.update-last-check';
	const UPDATE_DISMISSED_TAG_KEY = 'party-player.dismissed-update-tag';
	let updateStatus = $state<UpdateStatus | null>(null);
	let updateChecking = $state(false);
	let updateInstalling = $state(false);
	let updateProgress = $state<{ downloaded: number; total: number | null } | null>(null);
	let updateError = $state<string | null>(null);
	let updateLastCheckedAt = $state<number | null>(null);
	let updateDismissedTag = $state<string | null>(null);
	let updateAutoTimer: ReturnType<typeof setTimeout> | undefined;
	let autoUpdateCheckStarted = false;
	let updateNoticeChecked = false;
	let updateInstalledNoticeShown = false;

	// -----------------------------------------------------------------------
	// Derived view data
	// -----------------------------------------------------------------------

	const partyName = $derived(snapshot?.party_name?.trim() || 'Party Player');
	const devBranchLabel = $derived.by(() => {
		const branch = sanitizeDevBranch(appInfo?.git_branch);
		const commit = sanitizeDevCommit(appInfo?.git_commit);
		if (!branch && !commit) return null;
		if (branch && commit) return `${branch} @ ${commit}`;
		return branch ?? `dev · ${commit}`;
	});
	const updateBannerVisible = $derived.by(() => {
		if (
			!booted ||
			!updateStatus?.update_available ||
			!updateStatus.latest_tag ||
			updateStatus.latest_tag === updateDismissedTag
		) {
			return false;
		}
		if (appInfo?.version) {
			const target = updateStatus.latest_version ?? updateStatus.latest_tag;
			if (isVersionAtLeast(appInfo.version, target) === true) return false;
		}
		return true;
	});
	const updateProgressPercent = $derived.by(() => {
		if (!updateProgress || !updateProgress.total || updateProgress.total <= 0) return null;
		return Math.max(
			0,
			Math.min(100, Math.round((updateProgress.downloaded / updateProgress.total) * 100))
		);
	});
	const updateProgressLabel = $derived.by(() => {
		if (!updateInstalling) return null;
		if (updateProgressPercent != null) return `Downloading update… ${updateProgressPercent}%`;
		if (updateProgress) {
			return `Downloading update… ${Math.max(1, Math.round(updateProgress.downloaded / 1024))} KB`;
		}
		return 'Preparing update…';
	});
	const updateProgressWidth = $derived(updateProgressPercent ?? (updateInstalling ? 5 : 0));
	const current = $derived(snapshot?.current_playback ?? null);
	const currentSkip = $derived.by<SkipView | null>(() => {
		const skip = snapshot?.skip ?? null;
		if (!skip || !current || skip.playback_id !== current.playback_id) return null;
		return skip;
	});
	const currentSkipOpen = $derived(Boolean(currentSkip?.open));
	const hostHasVoted = $derived(currentSkip?.host_vote != null);
	const skipVoteDisabled = $derived(skipBusy || hostHasVoted);
	const skipVoteActionTitle = $derived.by(() => {
		if (currentSkip && !currentSkip.open) {
			return 'Skip vote is closed for this track — use Remove / Moderate for a host override';
		}
		if (hostHasVoted) {
			return currentSkip?.host_vote === 'no'
				? 'You voted Keep on this skip vote'
				: 'You voted Yes on this skip vote';
		}
		if (currentSkipOpen) return 'Vote Yes on the open skip vote (S)';
		return 'Open a skip vote and vote Yes (S)';
	});
	const currentInsight = $derived(
		current ? (trackInsights[`${current.provider}:${current.source_id}`] ?? null) : null
	);
	const members = $derived(snapshot?.members ?? []);
	const hostParticipantId = $derived(members.find((member) => member.is_host)?.participant ?? null);
	const currentLikedByHost = $derived.by(() => {
		if (!current || !hostParticipantId) return false;
		return Array.isArray(current.liked_by) && current.liked_by.includes(hostParticipantId);
	});
	const currentLikeCount = $derived.by(() => {
		if (!current) return 0;
		if (typeof current.like_count === 'number' && Number.isFinite(current.like_count)) {
			return Math.max(0, current.like_count);
		}
		return Array.isArray(current.liked_by) ? current.liked_by.length : 0;
	});
	const autoDjProfile = $derived<AutoDjProfile>(appSettings?.auto_dj_profile ?? 'smart');
	const autoDjEnabled = $derived(autoDjProfile !== 'off');
	const pendingJoins = $derived(snapshot?.pending_joins ?? []);
	const pendingProposals = $derived(snapshot?.pending_proposals ?? []);
	const nextProposal = $derived(pendingProposals[0] ?? null);
	const transitionChipView = $derived.by<TransitionChipView | null>(() => {
		const next = nextProposal;
		if (!next) return null;
		const transition = currentInsight?.transition ?? null;
		const title = transition?.next_title?.trim() || next.title;
		if (transition?.failed) {
			return {
				text: `Next: ${title} · ${styleLabel(transition.style)}`,
				state: 'Fallback',
				tone: 'border-rose-400/25 bg-rose-500/10 text-rose-100',
				pending: false,
				title:
					transition.failure_reason ||
					transition.reasons.join(' · ') ||
					'Auto-DJ fell back to a standard fade.'
			};
		}
		if (!transition || !transition.ready) {
			const manual = Boolean(transition?.override);
			return {
				text: manual
					? 'Transition: Manual (analysis pending)'
					: 'Transition: Auto (analysis pending)',
				state: manual ? 'Manual' : null,
				tone: 'border-amber-300/25 bg-amber-400/10 text-amber-100',
				pending: true,
				title: 'Choose a transition style, or wait for analysis to finish.'
			};
		}
		const label = styleLabel(transition.style);
		const state: TransitionChipView['state'] = transition.override
			? 'Manual'
			: transition.attached
				? 'Ready'
				: 'Planned';
		const tone = transition.override
			? 'border-amber-300/25 bg-amber-400/10 text-amber-100'
			: transition.attached
				? 'border-fuchsia-300/25 bg-fuchsia-500/10 text-fuchsia-100'
				: 'border-white/[0.1] bg-white/[0.05] text-white/60';
		return {
			text: `Next: ${title} · ${label}`,
			state,
			tone,
			pending: false,
			title: transition.reasons.join(' · ') || 'Change transition mix'
		};
	});
	const currentTransitionSummary = $derived.by<string | null>(() => {
		if (!current) return null;
		const transition = currentInsight?.transition ?? null;
		if (!transition) return 'Mix: Auto (pending)';
		if (transition.failed) return 'Mix: fallback fade';
		if (!transition.ready) {
			return transition.override ? 'Mix: Manual (pending)' : 'Mix: Auto (pending)';
		}
		const label = styleLabel(transition.style);
		return `Mix: ${label}${transition.override ? ' · Manual' : ''}`;
	});
	const analysisDetails = $derived.by<Array<{ label: string; value: string }> | null>(() => {
		const insight = currentInsight;
		if (!insight) return null;
		const items: Array<{ label: string; value: string }> = [];
		if (insight.bpm != null && Number.isFinite(insight.bpm)) {
			const conf = insight.bpm_confidence;
			const confLabel =
				conf != null && Number.isFinite(conf)
					? ` · ${Math.round(Math.min(1, Math.max(0, conf)) * 100)}% conf.`
					: '';
			let octaveNote = '';
			const raw = insight.bpm_raw;
			if (raw != null && Number.isFinite(raw) && Math.abs(raw - insight.bpm) > 0.5) {
				if (Math.abs(insight.bpm - raw * 2) <= 1.5)
					octaveNote = ` (detected ${Math.round(raw)} ×2)`;
				else if (Math.abs(insight.bpm - raw / 2) <= 1.5)
					octaveNote = ` (detected ${Math.round(raw)} ÷2)`;
				else octaveNote = ` (raw ${Math.round(raw)})`;
			}
			items.push({ label: 'BPM', value: `${Math.round(insight.bpm)}${octaveNote}${confLabel}` });
		}
		const keys = [insight.musical_key, insight.key_camelot]
			.filter((value): value is string => Boolean(value && value.trim()))
			.map((value) => value.trim());
		if (keys.length > 0) items.push({ label: 'Key', value: keys.join(' · ') });
		const intro = percentLabel(insight.intro_energy);
		if (intro) items.push({ label: 'Intro energy', value: intro });
		const outro = percentLabel(insight.outro_energy);
		if (outro) items.push({ label: 'Outro energy', value: outro });
		const vocal = percentLabel(insight.vocal_score);
		if (vocal) items.push({ label: 'Vocal', value: vocal });
		const rms = dbfsLabel(insight.rms_dbfs);
		if (rms) items.push({ label: 'RMS', value: rms });
		const peak = dbfsLabel(insight.peak_dbfs);
		if (peak) items.push({ label: 'Peak', value: peak });
		return items.length > 0 ? items : null;
	});
	const joinPolicy = $derived<JoinPolicy>(snapshot?.join_policy ?? 'open');
	const policyHint = $derived(
		POLICIES.find((option) => option.value === joinPolicy)?.hint ?? POLICIES[0].hint
	);
	const policyLabel = $derived(
		POLICIES.find((option) => option.value === joinPolicy)?.label ?? 'Open'
	);
	const guestInfo = $derived(runtime?.guest_running ? runtime.info : null);
	const publicUrl = $derived.by(() => {
		const direct = runtime?.public_invite_url?.trim();
		if (direct) return direct;
		return publicInviteUrl(runtime?.info, runtime?.tunnel) ?? '';
	});
	const partyActive = $derived(Boolean(runtime?.active));
	const usingPublicInvite = $derived(Boolean(publicUrl) && !showLanInvite);
	const displayedInviteUrl = $derived(
		usingPublicInvite ? publicUrl : (guestInfo?.invite_url ?? '')
	);
	const displayedQrSvg = $derived(
		usingPublicInvite
			? runtime?.public_qr_svg ||
					(publicInviteQr?.url === publicUrl ? (publicInviteQr.svg ?? '') : '')
			: (guestInfo?.qr_svg ?? '')
	);
	const localBaseUrl = $derived(guestInfo?.local_url ?? runtime?.info?.local_url ?? '');
	const lanScreenUrl = $derived(guestInfo?.screen_url ?? null);
	const publicScreenUrl = $derived.by(() => {
		if (!publicUrl) return null;
		if (publicUrl.includes('/join#')) return publicUrl.replace('/join#', '/screen#');
		if (publicUrl.includes('/join')) return publicUrl.replace('/join', '/screen');
		return null;
	});
	const canOpenPartyScreenWindow = $derived(
		Boolean(appInfo && !/(android|ios)/i.test(appInfo.target))
	);
	const youtubeUnavailable = $derived(Boolean(providerHealth && !providerHealth.youtube.available));
	const soundcloudUnavailable = $derived(
		Boolean(providerHealth && !providerHealth.soundcloud.available)
	);
	const providerBannerMessage = $derived.by(() => {
		if (!youtubeUnavailable) return '';
		if (soundcloudUnavailable) {
			return 'YouTube is temporarily unavailable (403) and SoundCloud is unavailable too.';
		}
		return 'YouTube is temporarily unavailable (403) — showing SoundCloud results.';
	});
	const providerBannerVisible = $derived(youtubeUnavailable && !providerHealthDismissed);
	const waveformForCurrent = $derived(
		waveform && waveform.playback_id === current?.playback_id ? waveform : null
	);
	const waveformStatus = $derived.by(() => {
		if (!current) return 'idle';
		if (!waveformForCurrent) return 'loading';
		if (waveformForCurrent.status) return waveformForCurrent.status;
		return waveformForCurrent.ready ? 'ready' : 'loading';
	});
	const waveformPeaks = $derived.by(() => {
		const data = waveformForCurrent;
		if (!data || !data.ready || data.status === 'unavailable') return [];
		return data.peaks.filter((value) => Number.isFinite(value));
	});
	const waveformHasPeaks = $derived(
		waveformPeaks.length > 0 && waveformPeaks.some((value) => value > 0)
	);
	const waveformLoading = $derived(Boolean(current) && waveformStatus === 'loading');
	const waveformUnavailable = $derived(Boolean(current) && !waveformLoading && !waveformHasPeaks);
	const durationSecs = $derived.by<number | null>(() => {
		if (
			typeof playback?.duration_secs === 'number' &&
			Number.isFinite(playback.duration_secs) &&
			playback.duration_secs > 0
		) {
			return playback.duration_secs;
		}
		if (
			waveformForCurrent?.duration_secs != null &&
			Number.isFinite(waveformForCurrent.duration_secs) &&
			waveformForCurrent.duration_secs > 0
		) {
			return waveformForCurrent.duration_secs;
		}
		if (current) {
			const known = knownDurations[`${current.provider}:${current.source_id}`];
			if (typeof known === 'number' && Number.isFinite(known) && known > 0) return known;
		}
		return null;
	});
	const nowMixMarkers = $derived.by(() => {
		const transition = currentInsight?.transition ?? null;
		const duration = durationSecs;
		if (!transition || transition.failed || !transition.ready) return null;
		if (duration == null || !Number.isFinite(duration) || duration <= 0) return null;
		const clampSecs = (value: number) =>
			Math.min(duration, Math.max(0, Number.isFinite(value) ? value : 0));
		const startSecs = clampSecs(transition.outgoing_start_secs);
		const endSecs = clampSecs(transition.outgoing_end_secs);
		if (endSecs <= startSecs) return null;
		const incomingPlayAtSecs = clampSecs(
			transition.incoming_play_at_secs ?? transition.outgoing_start_secs
		);
		return {
			startSecs,
			endSecs,
			incomingPlayAtSecs,
			overlapSecs:
				typeof transition.overlap_secs === 'number' && Number.isFinite(transition.overlap_secs)
					? Math.max(0, transition.overlap_secs)
					: 0,
			style: transition.style,
			failed: false
		};
	});
	const nowMixLegendTone = $derived(
		nowMixMarkers &&
			(nowMixMarkers.overlapSecs > 0.05 ||
				/crossfade|blend|echo|bass_swap|filter_sweep|downbeat_cut/i.test(nowMixMarkers.style))
			? 'bg-fuchsia-300/80'
			: 'bg-amber-300/80'
	);
	const elapsed = $derived.by<number | null>(() => {
		if (anchorPos == null) return playback?.position_secs ?? null;
		if (!anchorRunning) return anchorPos;
		return anchorPos + Math.max(0, (clockNow - anchorAt) / 1000);
	});
	const displayPosition = $derived<number | null>(elapsed);
	const progressPct = $derived(
		displayPosition != null && durationSecs
			? Math.min(100, Math.max(0, (displayPosition / durationSecs) * 100))
			: 0
	);
	const lyricsActiveIndex = $derived.by(() => {
		if (!lyrics || lyrics.status !== 'synced' || displayPosition == null) return -1;
		let active = -1;
		for (let index = 0; index < lyrics.lines.length; index += 1) {
			const time = lyrics.lines[index].time_secs;
			if (typeof time !== 'number') continue;
			if (time <= displayPosition + 0.12) active = index;
			else break;
		}
		// Timestamped empty lines mark instrumental breaks: highlight nothing (and do not scroll).
		if (active >= 0 && !lyrics.lines[active]?.text.trim()) return -1;
		return active;
	});
	const playbackSeekAvailable = $derived(
		Boolean(current) &&
			playback?.seekable !== false &&
			!(playback?.preparing || audioBusy || skipBusy || moderateBusy || awaitingAudio)
	);
	const seekable = $derived(playbackSeekAvailable && durationSecs != null);
	const seekDisabledReason = $derived.by(() => {
		if (!current) return 'Nothing playing';
		if (audioState === 'loading') return 'Seek available once audio starts';
		if (playback?.seekable === false) return 'Seek available once the track finishes downloading';
		if (durationSecs == null) return 'Duration is not known yet';
		if (seekBusy) return 'Seeking…';
		return 'Seek in current track';
	});
	const queueDurationSecs = $derived(
		pendingProposals.reduce(
			(total, proposal) =>
				total + (knownDurations[`${proposal.provider}:${proposal.source_id}`] ?? 0),
			0
		)
	);
	const queueKnownDurationCount = $derived(
		pendingProposals.filter(
			(proposal) => knownDurations[`${proposal.provider}:${proposal.source_id}`] != null
		).length
	);
	const queueDurationLabel = $derived.by(() => {
		if (pendingProposals.length === 0) return '';
		if (queueKnownDurationCount === pendingProposals.length && queueDurationSecs > 0) {
			return formatDuration(queueDurationSecs);
		}
		if (queueKnownDurationCount > 0) {
			return `${formatDuration(queueDurationSecs)} + ${pendingProposals.length - queueKnownDurationCount} unknown`;
		}
		return '';
	});
	const fairnessTooltip =
		'Sliding rounds: one title per participant per round; every round is ordered by BPM/style compatibility, anchored on the previous round last title.';
	const queueGroups = $derived(groupQueueByRound(pendingProposals));

	const liveState = $derived.by<'live' | 'starting' | 'offline' | 'unknown'>(() => {
		if (!runtime) return 'unknown';
		if (runtime.active && runtime.guest_running) return 'live';
		if (runtime.active) return 'starting';
		return 'offline';
	});

	const liveStatusLabel = $derived.by(() => {
		if (!runtime) return booted ? 'Party status offline' : 'Loading party status';
		if (liveState === 'live') return 'Party is live';
		if (liveState === 'starting') return 'Party is starting…';
		return 'Party is offline';
	});

	const liveStatusDotClass = $derived.by(() => {
		if (!runtime) return 'bg-white/25';
		if (liveState === 'live') return 'live-dot bg-emerald-400';
		if (liveState === 'starting') return 'bg-amber-400';
		return 'bg-white/30';
	});

	const inlinePlaybackError = $derived.by(() => {
		if (!current || playbackErrorDismissed) return null;
		if (lastPlaybackError) return lastPlaybackError;
		const insightError = currentInsight?.error?.trim();
		if (insightError) {
			return friendlySourceError(
				insightError,
				'This track hit a playback issue. Try skipping or replaying it.'
			);
		}
		return null;
	});

	const audioState = $derived.by<AudioState>(() => {
		if (!current) return 'idle';
		if (playback?.playing) return playback.paused ? 'paused' : 'playing';
		if (playback?.preparing || audioBusy || skipBusy || moderateBusy || awaitingAudio) {
			return 'loading';
		}
		return 'idle';
	});

	const preparingLabel = $derived.by(() => {
		if (!playback?.preparing) return 'Starting audio…';
		if (playback.prepare_progress != null) {
			return `Preparing… ${Math.min(100, Math.max(0, Math.round(playback.prepare_progress * 100)))}%`;
		}
		const bytes = playback.prepare_bytes ?? 0;
		if (bytes > 0) return `Preparing… ${(bytes / 1_048_576).toFixed(1)} MB`;
		return 'Preparing…';
	});

	const fairQueueHint = $derived.by(() => {
		const round = snapshot?.current_round?.number ?? queueGroups[0]?.round ?? null;
		if (round != null) return `Round ${round} · one title per person`;
		return 'One title per person per round';
	});

	const notificationPreferences = $derived<Required<NotificationPreferences>>({
		master_muted: appSettings?.notifications?.master_muted ?? false,
		guest_presence: appSettings?.notifications?.guest_presence ?? true,
		skip_votes: appSettings?.notifications?.skip_votes ?? true,
		likes: appSettings?.notifications?.likes ?? true,
		queue: appSettings?.notifications?.queue ?? true
	});
	const hostLabelText = $derived(resolveHostLabel(snapshot, appSettings));
	const hostDisplayName = $derived(resolveHostDisplayName(snapshot, appSettings));
	const currentIsHost = $derived(
		Boolean(
			current && (current.participant === 'host' || current.participant === hostParticipantId)
		)
	);
	const autoFillEnabled = $derived(appSettings?.auto_fill_enabled ?? true);
	const autoFillPending = $derived(autoFillPendingProposal(snapshot));
	const pauseAnalysisOnBattery = $derived(appSettings?.pause_analysis_on_battery ?? true);
	const effectivePowerStatus = $derived.by<NormalizedPowerState | null>(() => {
		const fromCommand = powerStatus ?? normalizePowerState(appSettings?.power_state);
		if (fromCommand) return fromCommand;
		if (
			typeof appSettings?.analysis_paused_by_power === 'boolean' ||
			appSettings?.analysis_pause_reason
		) {
			return {
				available: true,
				onBattery: null,
				charging: null,
				lowBattery: null,
				powerSaver: null,
				batteryPercent: null,
				backgroundPaused: appSettings.analysis_paused_by_power ?? null,
				reason: appSettings.analysis_pause_reason ?? null
			};
		}
		return null;
	});
	const powerStatusCode = $derived(
		analysisPowerStatusCode(effectivePowerStatus, pauseAnalysisOnBattery)
	);
	const powerStatusText = $derived.by(() => {
		const code = powerStatusCode;
		if (code === 'unavailable') return t('settings.analysis.statusUnavailable');
		if (code === 'paused') {
			const reason = effectivePowerStatus?.reason?.trim();
			return reason
				? t('settings.analysis.statusPaused', { reason })
				: t('settings.analysis.statusPausedDefault');
		}
		if (code === 'power_saver') return t('settings.analysis.statusPowerSaver');
		if (code === 'low_battery') return t('settings.analysis.statusLowBattery');
		if (code === 'on_battery') return t('settings.analysis.statusOnBattery');
		if (code === 'charging') return t('settings.analysis.statusCharging');
		if (!pauseAnalysisOnBattery) return t('settings.analysis.statusPluggedInPolicyOff');
		return t('settings.analysis.statusPluggedIn');
	});
	const powerBatteryLabel = $derived(
		effectivePowerStatus?.available && effectivePowerStatus.batteryPercent != null
			? t('settings.analysis.batteryPercent', { percent: effectivePowerStatus.batteryPercent })
			: null
	);
	const collectionPlaybackActive = $derived(
		isCollectionPlaybackActive(playback, { audioBusy, awaitingAudio })
	);

	const autoFillStatusText = $derived.by(() => {
		if (autoFillPending) {
			return t('settings.autofill.statusPending', { title: autoFillPending.title });
		}
		if (current?.auto_filled) {
			return t('settings.autofill.statusPlaying', { title: current.title });
		}
		return autoFillEnabled
			? t('settings.autofill.statusEnabled')
			: t('settings.autofill.statusDisabled');
	});
	const supportPlaybackActive = $derived(
		Boolean(current) ||
			Boolean(playback && (playback.playing || playback.paused || playback.preparing)) ||
			audioBusy ||
			skipBusy ||
			moderateBusy ||
			awaitingAudio
	);
	const supportPartyActive = $derived(Boolean(runtime?.active) || Boolean(runtime?.guest_running));
	const supportContextIdle = $derived(!supportPlaybackActive && !supportPartyActive);
	const supportOverlayBlocked = $derived(
		searchFocused ||
			suggestionsOpen ||
			notificationCenterOpen ||
			expandedOpen ||
			mobileQueueOpen ||
			collectionFoldersOpen ||
			transitionSheetOpen ||
			confirmRuntimeAction !== null ||
			confirmHostAccessAction !== null ||
			confirmModerateSkip ||
			confirmKick !== null ||
			confirmRemoveFolder !== null ||
			confirmClearScope !== null ||
			confirmImportMode !== null
	);
	const supportPromptSuppressed = $derived(
		!booted ||
			Boolean(bootError) ||
			supportPromptDismissedSession ||
			!supportContextIdle ||
			supportOverlayBlocked ||
			!documentVisible ||
			workspace === 'support' ||
			workspace === 'contributors'
	);
	const supportPromptShouldShow = $derived(
		canDisplaySupportPrompt(supportPromptState, { suppressed: supportPromptSuppressed })
	);
	const supportOptOut = $derived(
		supportPromptState?.opt_out ?? appSettings?.support_prompts?.opt_out ?? false
	);
	const runtimeConfirmCopy = $derived.by(() => {
		if (confirmRuntimeAction === 'stop') {
			return {
				title: 'Stop the party?',
				message:
					'Guests will be disconnected and the invite links will stop working until you start the party again.',
				confirmLabel: 'Stop party'
			};
		}
		if (confirmRuntimeAction === 'restart') {
			return {
				title: 'Restart the party?',
				message:
					'The guest server, invite links and OpenTunnel route will briefly go offline while the party restarts.',
				confirmLabel: 'Restart party'
			};
		}
		return {
			title: t('settings.runtime.newRoomTitle'),
			message: t('settings.runtime.newRoomMessage'),
			confirmLabel: t('settings.runtime.newRoomConfirm')
		};
	});
	const supportRemindersAvailable = $derived(
		supportPromptState !== null || Boolean(appSettings?.support_prompts)
	);
	const supportReminderStatusText = $derived.by(() => {
		if (!supportPromptLoaded && !supportPromptState) return t('settings.support.loading');
		if (!supportPromptState) return t('settings.support.remindersUnavailable');
		const state = supportPromptState;
		if (state.opt_out) return t('settings.support.remindersOptedOut');
		if (!state.configured_channel_present) return t('settings.support.remindersPending');
		if (state.blocked_reason === 'snoozed') {
			const date = formatSupportDate(state.snoozed_until_unix ?? state.next_eligible_unix);
			return date
				? t('settings.support.remindersSnoozed', { date })
				: t('settings.support.remindersScheduledNoDate');
		}
		if (state.blocked_reason === 'first_use_grace') {
			const date = formatSupportDate(state.next_eligible_unix);
			return date
				? t('settings.support.remindersGraceDate', { date })
				: t('settings.support.remindersGrace');
		}
		if (state.blocked_reason === 'rolling_cap') return t('settings.support.remindersRollingCap');
		if (state.blocked_reason === 'scheduled') {
			const date = formatSupportDate(state.next_eligible_unix);
			return date
				? t('settings.support.remindersScheduled', { date })
				: t('settings.support.remindersScheduledNoDate');
		}
		if (state.blocked_reason === 'playback_active' || state.blocked_reason === 'party_running') {
			return t('settings.support.remindersActiveParty');
		}
		return t('settings.support.remindersEnabled');
	});
	const notificationUnreadCount = $derived(
		Math.max(0, Math.floor(Number(notifications.unread_count) || 0))
	);
	const notificationBellLabel = $derived(
		notificationUnreadCount > 0
			? `Notifications, ${notificationUnreadCount} unread${notificationPreferences.master_muted ? ', muted' : ''}`
			: `Notifications${notificationPreferences.master_muted ? ', muted' : ''}`
	);
	const notificationBellTitle = $derived(
		notificationUnreadCount > 0
			? `${notificationUnreadCount} unread notification${notificationUnreadCount === 1 ? '' : 's'}${notificationPreferences.master_muted ? ' · muted' : ''}`
			: notificationPreferences.master_muted
				? 'Notifications · muted'
				: 'Notifications'
	);
	const searchDurationFilterEnabled = $derived(appSettings?.search_duration_filter_enabled ?? true);
	const normalizedSearchDurationMinutes = $derived(
		normalizeSearchDurationMinutes(appSettings?.search_duration_filter_minutes ?? 8)
	);
	const submittedMediaUrl = $derived(detectMediaUrl(submittedQuery)?.url ?? null);
	const searchVisibility = $derived(
		searchResultVisibility(results, {
			provider: providerFilter,
			durationFilterEnabled: searchDurationFilterEnabled,
			durationFilterMinutes: normalizedSearchDurationMinutes
		})
	);
	const durationFilteredResults = $derived(
		submittedMediaUrl ? results : searchVisibility.durationFiltered
	);
	const durationHiddenResultCount = $derived(
		submittedMediaUrl ? 0 : Math.max(0, results.length - durationFilteredResults.length)
	);
	const filteredResults = $derived(submittedMediaUrl ? results : searchVisibility.visible);
	const groupedResultRows = $derived(groupSearchResultRows(filteredResults));
	const artistChipProvider = $derived(artistFilterMeta?.provider ?? null);
	const artistChipIconUrl = $derived(artistFilterMeta?.icon_url ?? null);

	const deduplicatedHistory = $derived.by<TrackHistoryEntry[]>(() => {
		const seen = new Set<string>();
		const unique: TrackHistoryEntry[] = [];
		for (const entry of sortHistoryNewestFirst(history)) {
			const key = historyIdentityKey(entry);
			if (seen.has(key)) continue;
			seen.add(key);
			unique.push(entry);
		}
		return unique;
	});
	const historyDuplicateCount = $derived(Math.max(0, history.length - deduplicatedHistory.length));
	const historyCachedCount = $derived(deduplicatedHistory.filter((entry) => entry.cached).length);
	const filteredHistory = $derived.by(() => {
		const needle = historyQuery.trim().toLowerCase();
		if (!needle) return deduplicatedHistory;
		return deduplicatedHistory.filter((entry) => {
			const outcome = historyOutcome(entry);
			const outcomeSearch =
				outcome === 'skipped_by_vote'
					? 'skipped vote skip vote'
					: outcome === 'skipped_by_host'
						? 'skipped host host skip'
						: outcome === 'failed'
							? 'failure error'
							: '';
			const haystack = [
				entry.title,
				entry.artist ?? '',
				entry.display_name ?? '',
				entry.participant,
				providerLabel(entry.provider),
				entry.provider,
				`round ${entry.round}`,
				String(entry.round),
				historyOutcomeLabel(outcome),
				outcome,
				outcome.replaceAll('_', ' '),
				outcomeSearch
			]
				.join(' ')
				.toLowerCase();
			return haystack.includes(needle);
		});
	});

	const collectionFolders = $derived(collectionProgress?.folders ?? collection?.folders ?? []);
	const collectionTracks = $derived(collection?.tracks ?? []);
	const collectionServerTracks = $derived(
		collectionServerSupported === true && collectionPageLoaded ? collectionPageItems : []
	);
	const collectionKnownTracks = $derived(
		collectionTracks.length > 0 ? collectionTracks : collectionServerTracks
	);
	const searchSuggestionTerm = $derived((searchPreviewBase ?? query).trim());
	const collectionSuggestionLimit = $derived(suggestions.length > 0 ? 3 : 4);
	const collectionSearchSuggestions = $derived.by<CollectionTrack[]>(() => {
		const raw = searchSuggestionTerm.toLowerCase();
		if (!raw) return [];
		const terms = raw.split(/\s+/).filter(Boolean);
		const seen = new Set<string>();
		const matches: CollectionTrack[] = [];
		for (const track of collectionKnownTracks) {
			if (!track.cached) continue;
			const key = `${track.provider}:${track.source_id}`;
			if (seen.has(key)) continue;
			const haystack = collectionTrackSearchText(track);
			if (!terms.every((term) => haystack.includes(term))) continue;
			seen.add(key);
			matches.push(track);
		}
		return matches
			.sort((left, right) => {
				const leftTitle = left.title.trim().toLowerCase();
				const rightTitle = right.title.trim().toLowerCase();
				const rank = (title: string) => (title.startsWith(raw) ? 0 : title.includes(raw) ? 1 : 2);
				return (
					rank(leftTitle) - rank(rightTitle) ||
					leftTitle.localeCompare(rightTitle, undefined, { sensitivity: 'base' })
				);
			})
			.slice(0, collectionSuggestionLimit);
	});
	const remoteArtistSuggestions = $derived(
		mergeArtistSuggestions(suggestions).filter(
			(suggestion) =>
				suggestion.kind === 'artist' && Boolean(cleanArtist(suggestion.artist ?? suggestion.text))
		)
	);
	const filteredQuerySuggestions = $derived(
		suggestions.filter((suggestion) => {
			if (suggestion.kind === 'artist') return false;
			const lower = suggestion.text.trim().toLowerCase();
			if (!lower) return false;
			return !collectionSearchSuggestions.some(
				(track) => track.title.trim().toLowerCase() === lower
			);
		})
	);
	const combinedSuggestions = $derived.by<SearchSuggestionItem[]>(() => {
		const items: SearchSuggestionItem[] = [];
		const seenKeys = new Set<string>();
		const push = (item: SearchSuggestionItem) => {
			if (seenKeys.has(item.key)) return;
			seenKeys.add(item.key);
			items.push(item);
		};
		for (const track of collectionSearchSuggestions) {
			push({
				kind: 'collection',
				key: `collection:${track.key}`,
				track
			});
		}
		for (const suggestion of remoteArtistSuggestions) {
			const artist = cleanArtist(suggestion.artist ?? suggestion.text) ?? suggestion.text.trim();
			push({
				kind: 'artist',
				key: `artist:${artist.toLowerCase()}`,
				suggestion: {
					...suggestion,
					kind: 'artist',
					artist,
					text: suggestion.text.trim() || artist
				}
			});
		}
		for (const suggestion of filteredQuerySuggestions) {
			const text = suggestion.text.trim();
			if (!text) continue;
			push({
				kind: 'query',
				key: `query:${text.toLowerCase()}`,
				suggestion: { ...suggestion, kind: 'query', text }
			});
		}
		return items;
	});
	const showArtistResultsHeader = $derived(
		Boolean(submittedArtist && (searching || searched || results.length > 0))
	);
	const hasSuggestionDropdown = $derived(suggestionsOpen && combinedSuggestions.length > 0);
	const collectionPendingCount = $derived(
		collectionProgress?.pending_count ?? collection?.pending_count ?? 0
	);
	const collectionAnalyzingCount = $derived(
		collectionProgress?.analyzing_count ?? collection?.analyzing_count ?? 0
	);
	const collectionFolderStatsFromFolders = $derived.by(() => {
		let tracks = 0;
		let analyzed = 0;
		let failed = 0;
		let unanalyzed = 0;
		for (const folder of collectionFolders) {
			tracks += folder.track_count ?? 0;
			analyzed += folder.analyzed_count ?? 0;
			failed += folder.failed_count ?? 0;
			unanalyzed += folder.unanalyzed_count ?? 0;
		}
		return { tracks, analyzed, failed, unanalyzed };
	});
	const collectionCacheCount = $derived(
		typeof collection?.cache_track_count === 'number'
			? collection.cache_track_count
			: collectionTracks.filter((track) => track.origin === 'cache').length
	);
	const collectionFolderTrackCount = $derived(
		typeof collection?.folder_track_count === 'number'
			? collection.folder_track_count
			: collectionTracks.length > 0
				? collectionTracks.filter((track) => track.origin === 'folder').length
				: collectionFolderStatsFromFolders.tracks
	);
	const collectionAnalyzedCount = $derived(
		typeof collection?.analyzed_track_count === 'number'
			? collection.analyzed_track_count
			: collectionTracks.length > 0
				? collectionTracks.filter((track) => track.analysis_state === 'done').length
				: collectionFolderStatsFromFolders.analyzed
	);
	const collectionFailedCount = $derived(
		typeof collection?.failed_track_count === 'number'
			? collection.failed_track_count
			: collectionTracks.length > 0
				? collectionTracks.filter((track) => track.analysis_state === 'failed').length
				: collectionFolderStatsFromFolders.failed
	);
	const collectionUnanalyzedCount = $derived(
		typeof collectionProgress?.unanalyzed_count === 'number'
			? collectionProgress.unanalyzed_count
			: typeof collection?.unanalyzed_count === 'number'
				? collection.unanalyzed_count
				: collectionTracks.length > 0
					? collectionTracks.filter((track) => track.analysis_state === 'unanalyzed').length
					: collectionFolderStatsFromFolders.unanalyzed
	);
	const collectionActivitySource = $derived(
		collection
			? {
					...collection,
					folders: collectionFolders,
					pending_count: collectionPendingCount,
					analyzing_count: collectionAnalyzingCount,
					unanalyzed_count: collectionUnanalyzedCount,
					metadata_probed_count:
						collectionProgress?.metadata_probed_count ?? collection.metadata_probed_count,
					metadata_pending_count:
						collectionProgress?.metadata_pending_count ?? collection.metadata_pending_count
				}
			: collection
	);
	const collectionActivity = $derived(
		collectionActivityState(
			collectionActivitySource,
			effectivePowerStatus,
			collectionPlaybackActive
		)
	);
	const collectionTotalTracks = $derived(
		typeof collection?.total_tracks === 'number' && collection.total_tracks > 0
			? collection.total_tracks
			: collectionTracks.length > 0
				? collectionTracks.length
				: collectionFolderTrackCount + collectionCacheCount > 0
					? collectionFolderTrackCount + collectionCacheCount
					: collectionPageTotal
	);
	const collectionFilterOptions = $derived.by(() => {
		const local = collectionTagOptions(collectionKnownTracks);
		const server = collectionServerFilterOptions;
		return {
			styles: local.styles,
			artists: mergeSortedFilterOptions(server?.artists ?? [], local.artists),
			albums: mergeSortedFilterOptions(server?.albums ?? [], local.albums),
			genres: mergeSortedFilterOptions(server?.genres ?? [], local.genres),
			formats: local.formats,
			years: [...new Set([...(server?.years ?? []), ...local.years])].sort(
				(left, right) => left - right
			)
		};
	});
	const collectionStyles = $derived(collectionFilterOptions.styles);
	const collectionArtists = $derived(collectionFilterOptions.artists);
	const collectionAlbums = $derived(collectionFilterOptions.albums);
	const collectionGenres = $derived(collectionFilterOptions.genres);
	const collectionFormats = $derived(collectionFilterOptions.formats);
	const collectionHasLibrary = $derived(
		collectionTotalTracks > 0 || collectionKnownTracks.length > 0 || collectionFolders.length > 0
	);
	const collectionYearFromValue = $derived(parseCollectionYear(collectionYearFrom));
	const collectionYearToValue = $derived(parseCollectionYear(collectionYearTo));
	const collectionEffectiveYear = $derived(
		effectiveYearRange(collectionYearFromValue, collectionYearToValue)
	);
	const collectionFilterValues = $derived.by<CollectionFilterValues>(() => ({
		query: collectionQuery,
		origin: collectionOrigin,
		likedOnly: collectionLikedOnly,
		style: collectionStyle,
		artist: collectionArtist,
		album: collectionAlbum,
		genre: collectionGenre,
		format: collectionFormat,
		yearFrom: collectionEffectiveYear.from,
		yearTo: collectionEffectiveYear.to,
		sort: collectionSort
	}));
	const collectionFiltersActive = $derived(
		Boolean(
			collectionQuery.trim() ||
			collectionOrigin !== 'all' ||
			collectionStyle !== 'all' ||
			collectionArtist !== 'all' ||
			collectionAlbum !== 'all' ||
			collectionGenre !== 'all' ||
			collectionFormat !== 'all' ||
			collectionYearFrom.trim() ||
			collectionYearTo.trim() ||
			collectionLikedOnly ||
			collectionSort !== 'title'
		)
	);
	const filteredCollectionTracks = $derived.by<CollectionTrack[]>(() =>
		queryCollectionFallback(collectionTracks, collectionFilterValues)
	);
	const collectionFallbackVisibleTracks = $derived(
		filteredCollectionTracks.slice(0, collectionFallbackLimit)
	);
	const collectionUsingServerQuery = $derived(
		collectionServerSupported === true && collectionPageLoaded
	);
	const displayedCollectionTracks = $derived(
		collectionUsingServerQuery ? collectionPageItems : collectionFallbackVisibleTracks
	);
	const collectionResultTotal = $derived(
		collectionUsingServerQuery
			? Math.max(collectionPageTotal, collectionPageItems.length)
			: filteredCollectionTracks.length
	);
	const collectionHasMore = $derived(
		collectionUsingServerQuery
			? collectionPageHasMore
			: filteredCollectionTracks.length > collectionFallbackVisibleTracks.length
	);
	const collectionRemainingCount = $derived(
		Math.max(0, collectionResultTotal - displayedCollectionTracks.length)
	);
	const collectionActiveFilterChips = $derived.by<
		Array<{ key: CollectionFilterKey; label: string }>
	>(() => {
		const chips: Array<{ key: CollectionFilterKey; label: string }> = [];
		const queryText = collectionQuery.trim();
		if (queryText) {
			chips.push({ key: 'query', label: t('sounds.chipQuery', { value: queryText }) });
		}
		if (collectionLikedOnly) {
			chips.push({ key: 'liked', label: t('sounds.chipLiked') });
		}
		if (collectionOrigin !== 'all') {
			const originLabel =
				COLLECTION_ORIGINS.find((option) => option.value === collectionOrigin)?.label ??
				collectionOrigin;
			chips.push({ key: 'origin', label: t('sounds.chipOrigin', { value: originLabel }) });
		}
		if (collectionStyle !== 'all') {
			chips.push({
				key: 'style',
				label: t('sounds.chipStyle', { value: styleTagLabel(collectionStyle) })
			});
		}
		if (collectionArtist !== 'all') {
			chips.push({ key: 'artist', label: t('sounds.chipArtist', { value: collectionArtist }) });
		}
		if (collectionAlbum !== 'all') {
			chips.push({ key: 'album', label: t('sounds.chipAlbum', { value: collectionAlbum }) });
		}
		if (collectionGenre !== 'all') {
			chips.push({ key: 'genre', label: t('sounds.chipGenre', { value: collectionGenre }) });
		}
		if (collectionFormat !== 'all') {
			chips.push({ key: 'format', label: t('sounds.chipFormat', { value: collectionFormat }) });
		}
		if (collectionYearFromValue != null || collectionYearToValue != null) {
			const from = collectionEffectiveYear.from;
			const to = collectionEffectiveYear.to;
			const yearText =
				from != null && to != null ? `${from}–${to}` : from != null ? `≥ ${from}` : `≤ ${to}`;
			chips.push({ key: 'year', label: t('sounds.chipYear', { value: yearText }) });
		}
		if (collectionSort !== 'title') {
			const sortLabel =
				COLLECTION_SORTS.find((option) => option.value === collectionSort)?.label ?? collectionSort;
			chips.push({ key: 'sort', label: t('sounds.chipSort', { value: sortLabel }) });
		}
		return chips;
	});

	const hasMoreResults = $derived(Boolean(nextCursor));

	const selectedProviderLabel = $derived(
		PROVIDERS.find((provider) => provider.value === providerFilter)?.label ?? 'All'
	);

	const auditEntries = $derived([...(snapshot?.audit ?? [])].reverse().slice(0, 60));

	const presenceRows = $derived.by<PresenceRow[]>(() => {
		const byId = new Map(members.map((member) => [member.participant, member]));
		const rows: PresenceRow[] = [];
		if (presenceAvailable) {
			for (const entry of presence) {
				const member: MemberView = byId.get(entry.participant) ?? {
					participant: entry.participant,
					display_name: entry.display_name,
					pending_count: 0,
					played_count: 0,
					is_host: entry.participant === 'host'
				};
				const isHost = Boolean(member.is_host) || entry.participant === 'host';
				const online = isHost ? true : Boolean(entry.online);
				const lastSeen = isHost ? null : (entry.last_seen_secs ?? null);
				rows.push({
					member: { ...member, display_name: member.display_name || entry.display_name },
					isHost,
					online,
					lastSeen,
					statusLabel: presenceLabel(online, lastSeen)
				});
			}
			if (!rows.some((row) => row.isHost)) {
				const host = members.find((member) => member.is_host);
				if (host) {
					rows.unshift({
						member: host,
						isHost: true,
						online: true,
						lastSeen: null,
						statusLabel: presenceLabel(true, null)
					});
				}
			}
		} else {
			for (const member of members) {
				const isHost = Boolean(member.is_host);
				rows.push({
					member,
					isHost,
					online: isHost,
					lastSeen: null,
					statusLabel: presenceLabel(isHost, null)
				});
			}
		}
		const hosts = rows.filter((row) => row.isHost);
		const guests = rows
			.filter((row) => !row.isHost)
			.sort((a, b) => Number(b.online) - Number(a.online));
		return [...hosts, ...guests];
	});
	const onlineCount = $derived(presenceRows.filter((row) => row.online).length);

	const tvLinks = $derived.by(() => {
		const links: Array<{
			key: 'lan' | 'public';
			label: string;
			url: string;
			qr: string | null;
			qrError: string | null;
		}> = [];
		if (publicScreenUrl) {
			links.push({
				key: 'public',
				label: 'Tunnel screen · OpenTunnel',
				url: publicScreenUrl,
				qr: publicScreenQr?.url === publicScreenUrl ? publicScreenQr.svg : null,
				qrError: publicScreenQr?.url === publicScreenUrl ? publicScreenQr.error : null
			});
		}
		if (lanScreenUrl) {
			links.push({
				key: 'lan',
				label: 'LAN screen',
				url: lanScreenUrl,
				qr: lanScreenQr?.url === lanScreenUrl ? lanScreenQr.svg : null,
				qrError: lanScreenQr?.url === lanScreenUrl ? lanScreenQr.error : null
			});
		}
		return links;
	});

	function presenceLabel(online: boolean, lastSeen: number | null): string {
		if (online) return 'Online';
		return formatLastSeen(lastSeen);
	}

	function providerLabel(provider: string): string {
		if (provider === 'youtube') return 'YouTube';
		if (provider === 'soundcloud') return 'SoundCloud';
		if (provider === 'local') return 'Local';
		return provider;
	}

	function styleTagLabel(tag: string): string {
		return tag.replaceAll('_', ' ').trim() || tag;
	}

	function collectionStageLabel(stage: string | null): string {
		if (!stage) return 'working';
		const key = stage.trim().toLowerCase();
		return COLLECTION_STAGE_LABELS[key] ?? key;
	}

	function formatCollectionSize(bytes: number | null): string {
		if (bytes == null || !Number.isFinite(bytes) || bytes <= 0) return '';
		return formatByteSize(bytes);
	}

	function styleLabel(style: string): string {
		switch (style) {
			case 'reverb_blend':
				return 'Reverb blend';
			case 'riser_build':
				return 'Riser build';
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

	function percentLabel(value: number | null | undefined): string | null {
		if (value == null || !Number.isFinite(value)) return null;
		return `${Math.round(Math.min(1, Math.max(0, value)) * 100)}%`;
	}

	function dbfsLabel(value: number | null | undefined): string | null {
		if (value == null || !Number.isFinite(value)) return null;
		return `${value.toFixed(1)} dBFS`;
	}

	function friendlySourceError(raw: string, fallback: string): string {
		const firstLine =
			raw
				.split(/\r?\n/)
				.map((line) => line.trim())
				.find(Boolean) ?? '';
		const clean = firstLine.replace(/\s+/g, ' ').trim();
		if (!clean) return fallback;
		if (/panic|poison|__TAURI|invoke|stack|backtrace|TypeError/i.test(clean)) return fallback;
		if (/\b403\b|forbidden/i.test(clean)) {
			return 'The track source refused the request (403). Try skipping it or pick another track.';
		}
		if (/refused/i.test(clean)) {
			return 'The track source refused the request. It may be unavailable right now.';
		}
		if (/blocked|unavailable/i.test(clean)) {
			return 'This track source is temporarily unavailable. Try skipping it or pick another track.';
		}
		if (/timed? ?out|timeout/i.test(clean)) {
			return 'The track source took too long to respond. Try again or skip this track.';
		}
		if (/offline|network|connection/i.test(clean)) {
			return 'Network problem while loading the track. Check your connection and try again.';
		}
		const short = clean.length > 150 ? `${clean.slice(0, 147)}…` : clean;
		return short || fallback;
	}

	function noticeToPlaybackError(message: string): string | null {
		const clean = message.trim();
		if (!clean) return null;
		if (
			!/\b403\b|forbidden|refused|unavailable|blocked|failed to (?:load|play|resolve)|couldn['’]?t (?:load|play|resolve)|playback (?:failed|error)|source (?:failed|error)/i.test(
				clean
			)
		) {
			return null;
		}
		return friendlySourceError(
			clean,
			'The current track failed to load. Try skipping it or pick another track.'
		);
	}

	function dismissPlaybackError() {
		playbackErrorDismissed = true;
		lastPlaybackError = null;
	}

	function sortHistoryNewestFirst(entries: TrackHistoryEntry[]): TrackHistoryEntry[] {
		return [...entries].sort((a, b) => {
			const aTime = Number.isFinite(a.played_at_secs) ? a.played_at_secs : 0;
			const bTime = Number.isFinite(b.played_at_secs) ? b.played_at_secs : 0;
			return bTime - aTime;
		});
	}

	function historyIdentityKey(entry: TrackHistoryEntry): string {
		const provider = entry.provider?.trim().toLowerCase() ?? '';
		const sourceId = entry.source_id?.trim() ?? '';
		if (sourceId) return `${provider}:${sourceId}`;
		return `${entry.title.trim().toLowerCase()}|${(entry.artist ?? '').trim().toLowerCase()}`;
	}

	function historyOutcome(entry: TrackHistoryEntry): HistoryOutcome {
		return entry.outcome ?? 'completed';
	}

	function historyOutcomeLabel(outcome: HistoryOutcome): string {
		switch (outcome) {
			case 'playing':
				return 'Playing';
			case 'skipped_by_vote':
				return 'Skipped by vote';
			case 'skipped_by_host':
				return 'Skipped by host';
			case 'failed':
				return 'Failed';
			default:
				return 'Completed';
		}
	}

	function historyOutcomeTone(outcome: HistoryOutcome): string {
		switch (outcome) {
			case 'skipped_by_vote':
				return 'border-rose-400/25 bg-rose-500/10 text-rose-100';
			case 'skipped_by_host':
				return 'border-amber-300/25 bg-amber-400/10 text-amber-100';
			case 'failed':
				return 'border-rose-400/25 bg-rose-500/10 text-rose-100';
			case 'playing':
				return 'border-fuchsia-300/25 bg-fuchsia-500/10 text-fuchsia-100';
			default:
				return 'border-emerald-400/20 bg-emerald-500/10 text-emerald-100';
		}
	}

	function historySkipTitle(entry: TrackHistoryEntry): string | undefined {
		const yes = entry.skip_yes;
		const no = entry.skip_no;
		const eligible = entry.skip_eligible;
		if (yes == null && no == null && eligible == null) return undefined;
		return `${yes ?? 0} yes · ${no ?? 0} no · ${eligible ?? 0} eligible`;
	}

	function historyLikeCount(entry: TrackHistoryEntry): number {
		const count = entry.like_count;
		if (typeof count === 'number' && Number.isFinite(count)) return Math.max(0, count);
		return 0;
	}

	function formatHistoryTimestamp(seconds: number): string {
		if (!Number.isFinite(seconds) || seconds < 1_000_000_000) return '';
		const date = new Date(seconds * 1000);
		if (Number.isNaN(date.getTime())) return '';
		const now = new Date();
		const time = date.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' });
		if (date.toDateString() === now.toDateString()) return `Today · ${time}`;
		const yesterday = new Date(now);
		yesterday.setDate(now.getDate() - 1);
		if (date.toDateString() === yesterday.toDateString()) return `Yesterday · ${time}`;
		const sameYear = date.getFullYear() === now.getFullYear();
		const day = date.toLocaleDateString(
			undefined,
			sameYear
				? { month: 'short', day: 'numeric' }
				: { year: 'numeric', month: 'short', day: 'numeric' }
		);
		return `${day} · ${time}`;
	}

	function historyTimestampTitle(seconds: number): string | undefined {
		if (!Number.isFinite(seconds) || seconds < 1_000_000_000) return undefined;
		const date = new Date(seconds * 1000);
		return Number.isNaN(date.getTime()) ? undefined : date.toLocaleString();
	}

	function applyProviderHealth(
		next: ProviderHealth | null | undefined,
		options: { announce?: boolean } = {}
	) {
		if (!next || !next.youtube || !next.soundcloud) return;
		const wasUnavailable = providerHealth ? !providerHealth.youtube.available : false;
		const nowUnavailable = !next.youtube.available;
		providerHealth = next;
		if (nowUnavailable) {
			if (!wasUnavailable) {
				providerHealthDismissed = false;
				if (providerFilter === 'all' || providerFilter === 'youtube') {
					providerFilter = 'soundcloud';
					providerForcedByHealth = true;
				}
			}
			if (providerFilter === 'youtube') {
				providerFilter = 'soundcloud';
				providerForcedByHealth = true;
			}
		} else {
			if (providerForcedByHealth) {
				providerFilter = 'all';
				providerForcedByHealth = false;
			}
			if (wasUnavailable) {
				providerHealthDismissed = false;
				if (options.announce !== false) {
					toasts.success('YouTube is back', 'Search now includes YouTube again.');
				}
			}
		}
	}

	async function checkProviderHealthNow() {
		if (providerHealthCheckBusy) return;
		providerHealthCheckBusy = true;
		try {
			const next = await checkProviderHealth();
			if (disposed) return;
			applyProviderHealth(next, { announce: true });
			if (next?.youtube && !next.youtube.available) {
				toasts.info('YouTube is still unavailable', 'SoundCloud results remain available.');
			}
		} catch (err) {
			if (!disposed) {
				toasts.error(
					"Couldn't check provider status",
					friendlySourceError(errorMessage(err), 'Try again in a moment.')
				);
			}
		} finally {
			if (!disposed) providerHealthCheckBusy = false;
		}
	}

	function selectProviderFilter(value: ProviderFilter) {
		if (value === 'youtube' && youtubeUnavailable) {
			toasts.info('YouTube is unavailable', 'Showing SoundCloud results instead.');
			return;
		}
		if (value === 'soundcloud' && soundcloudUnavailable) {
			toasts.info('SoundCloud is unavailable', 'Try YouTube instead.');
			return;
		}
		providerFilter = value;
		providerForcedByHealth = false;
	}

	function handleHistorySearchKeydown(event: KeyboardEvent) {
		if (event.key === 'Enter') {
			event.preventDefault();
			(event.currentTarget as HTMLInputElement | null)?.blur();
		} else if (event.key === 'Escape') {
			event.preventDefault();
			if (historyQuery) historyQuery = '';
			else (event.currentTarget as HTMLInputElement | null)?.blur();
		}
	}

	function insightFor(provider?: string | null, sourceId?: string | null): TrackInsight | null {
		if (!provider || !sourceId) return null;
		return trackInsights[`${provider}:${sourceId}`] ?? null;
	}

	function mergeInsights(list: TrackInsight[]): void {
		const next: Record<string, TrackInsight> = {};
		for (const item of list) next[item.key] = item;
		trackInsights = next;
	}

	async function refreshTrackInsights() {
		if (disposed) return;
		try {
			const next = await getTrackInsights();
			if (!disposed) mergeInsights(next);
		} catch {
			// Keep the last known insights if the refresh fails.
		}
	}

	async function refreshAfterTransitionChange() {
		await refreshTrackInsights();
		if (disposed) return;
		try {
			const next = await getSnapshot();
			if (!disposed) snapshot = next;
		} catch {
			// The insights refresh already updated the transition preview.
		}
	}

	async function refreshPlaybackState() {
		try {
			const status = await getPlaybackStatus();
			if (!disposed) applyPlayback(status);
		} catch {
			// Keep the last known playback state; polling will retry.
		}
	}

	function analysisRetryKey(provider?: string | null, sourceId?: string | null): string | null {
		if (!provider || !sourceId) return null;
		return `${provider}:${sourceId}`;
	}

	function isRetryingAnalysis(provider?: string | null, sourceId?: string | null): boolean {
		const key = analysisRetryKey(provider, sourceId);
		return key ? analysisRetryKeys.has(key) : false;
	}

	async function retryAnalysis(provider?: string | null, sourceId?: string | null) {
		if (!provider || !sourceId) return;
		const key = `${provider}:${sourceId}`;
		if (analysisRetryKeys.has(key)) return;
		analysisRetryKeys = new Set(analysisRetryKeys).add(key);
		try {
			await analyzeTrackNow(provider, sourceId);
			if (disposed) return;
			toasts.success(
				'DJ analysis retry',
				'This track will be analyzed again when it is current or queued.'
			);
			void refreshTrackInsights();
		} catch (err) {
			if (!disposed) toasts.error("Couldn't retry DJ analysis", err);
		} finally {
			const next = new Set(analysisRetryKeys);
			next.delete(key);
			analysisRetryKeys = next;
		}
	}

	async function loadTransitionOptions() {
		const seq = ++transitionSheetSeq;
		transitionOptionsLoading = true;
		transitionOptionsError = null;
		try {
			const next = await getTransitionOptions();
			if (disposed || seq !== transitionSheetSeq) return;
			transitionOptions = next;
		} catch (err) {
			if (disposed || seq !== transitionSheetSeq) return;
			transitionOptionsError = errorMessage(err);
		} finally {
			if (!disposed && seq === transitionSheetSeq) transitionOptionsLoading = false;
		}
	}

	function loadTransitionSheet() {
		if (TransitionSheetLazy) return;
		transitionSheetLoadFailed = false;
		void import('../lib/components/TransitionSheet.svelte')
			.then((module) => {
				TransitionSheetLazy = module.default;
			})
			.catch(() => {
				transitionSheetLoadFailed = true;
			});
	}

	function openTransitionSheet() {
		if (!nextProposal) return;
		loadTransitionSheet();
		transitionReturnFocus =
			document.activeElement instanceof HTMLElement ? document.activeElement : null;
		transitionSheetOpen = true;
		transitionOptions = null;
		transitionOptionsError = null;
		transitionOptionsLoading = true;
		transitionSaving = null;
		void loadTransitionOptions();
	}

	function closeTransitionSheet() {
		if (!transitionSheetOpen) return;
		transitionSheetOpen = false;
		transitionSheetSeq += 1;
		transitionOptionsLoading = false;
		transitionSaving = null;
		const target = transitionReturnFocus;
		transitionReturnFocus = null;
		if (target) {
			void tick().then(() => {
				if (target.isConnected) target.focus();
			});
		}
	}

	async function selectTransitionOverride(style: string | null) {
		if (transitionSaving) return;
		const sheetSeq = transitionSheetSeq;
		transitionSaving = style ?? '__auto__';
		try {
			const next = await setTransitionOverride(style);
			if (disposed) return;
			transitionOptions = next;
			toasts.success(
				style === null ? 'Transition set to Auto' : `Transition set to ${styleLabel(style)}`,
				style === null
					? 'Auto-DJ will choose the mix based on the latest analysis.'
					: 'The upcoming transition will use this style.'
			);
			if (transitionSheetOpen && transitionSheetSeq === sheetSeq) closeTransitionSheet();
			void refreshAfterTransitionChange();
		} catch (err) {
			if (disposed) return;
			const message = errorMessage(err);
			const lower = message.toLowerCase();
			if (
				lower.includes('overlap') ||
				lower.includes('attach') ||
				lower.includes('already') ||
				lower.includes('in progress') ||
				lower.includes('started') ||
				lower.includes('underway') ||
				lower.includes('locked') ||
				lower.includes('active') ||
				lower.includes('committed')
			) {
				toasts.error(
					"Can't change the mix right now",
					'The transition is already underway. Try another mix for the next track.'
				);
			} else {
				toasts.error("Couldn't change the transition", message);
			}
		} finally {
			if (!disposed) transitionSaving = null;
		}
	}

	// -----------------------------------------------------------------------
	// Lifecycle
	// -----------------------------------------------------------------------

	$effect(() => {
		if (current) {
			const proposer = current.display_name ? ` by ${current.display_name}` : '';
			liveMessage = `Now playing: ${current.title}${proposer}`;
		} else {
			liveMessage = 'Nothing playing right now';
			if (expandedOpen) closeExpandedNowPlaying({ restoreFocus: false });
			expandedReturnFocus = null;
			if (transitionSheetOpen) closeTransitionSheet();
		}
	});

	$effect(() => {
		if (!nextProposal && transitionSheetOpen) closeTransitionSheet();
	});

	$effect(() => {
		const profile = appSettings?.auto_dj_profile;
		if (profile === 'smooth' || profile === 'smart') {
			if (lastAutoDjEnabledProfile !== profile) lastAutoDjEnabledProfile = profile;
		}
	});

	$effect(() => {
		const settingsName = appSettings?.host_name;
		const dirty = hostIdentityDirty;
		const busy = hostIdentityBusy;
		if (dirty || busy) return;
		hostNameDraft =
			typeof settingsName === 'string' && settingsName.trim() ? settingsName.trim() : 'Host';
	});

	$effect(() => {
		if (expandedOpen) {
			void tick().then(() => expandedCloseEl?.focus());
		}
	});

	$effect(() => {
		const id = current?.playback_id ?? null;
		if (id !== lastTrackId) {
			lastPlaybackError = null;
			playbackErrorDismissed = false;
		}
		if (!id) {
			awaitingAudio = false;
			lastTrackId = null;
			return;
		}
		if (id === lastTrackId) return;
		lastTrackId = id;
		if (awaitTimer) {
			clearTimeout(awaitTimer);
			awaitTimer = undefined;
		}
		if (!playback?.playing) {
			awaitingAudio = true;
			awaitTimer = setTimeout(() => {
				awaitingAudio = false;
				awaitTimer = undefined;
			}, 6000);
		} else {
			awaitingAudio = false;
		}
	});

	$effect(() => {
		const url = publicUrl || null;
		if (url && !previousPublicUrl) showLanInvite = false;
		previousPublicUrl = url;
	});

	$effect(() => {
		if (!supportPromptLoaded) return;
		const idle = booted && !bootError && supportContextIdle;
		if (!supportIdleInitialized) {
			supportIdleInitialized = true;
			supportWasIdle = idle;
			return;
		}
		if (idle && !supportWasIdle) {
			supportWasIdle = true;
			scheduleSupportPromptRefresh(600);
		} else if (!idle) {
			supportWasIdle = false;
			if (supportRefreshTimer) {
				clearTimeout(supportRefreshTimer);
				supportRefreshTimer = undefined;
			}
		}
	});

	$effect(() => {
		if (!supportPromptShouldShow) return;
		const state = supportPromptState;
		if (!state) return;
		const key = [
			state.eligible,
			state.opt_out,
			state.configured_channel_present,
			state.blocked_reason ?? '',
			state.snoozed_until_unix ?? '',
			state.next_eligible_unix ?? ''
		].join(':');
		if (supportPromptRecordedKey === key || supportPromptRecordInFlight) return;
		supportPromptRecordedKey = key;
		supportPromptRecordInFlight = true;
		void recordSupportPromptShown()
			.then((next) => {
				if (!disposed && next) supportPromptState = next;
			})
			.catch(() => {
				// Reminder IPC is best-effort; keep the UI quiet on older backends.
			})
			.finally(() => {
				supportPromptRecordInFlight = false;
			});
	});

	onMount(() => {
		disposed = false;
		const desktopQuery = window.matchMedia('(min-width: 1024px)');
		const syncDesktopLayout = () => {
			isDesktop = desktopQuery.matches;
			if (isDesktop) mobileQueueOpen = false;
		};
		syncDesktopLayout();
		desktopQuery.addEventListener('change', syncDesktopLayout);
		const syncOnline = () => {
			browserOnline = navigator.onLine;
		};
		const syncVisibility = () => {
			documentVisible = !document.hidden;
		};
		const syncSharedUrl = () => {
			if (!document.hidden) void checkSharedUrlAction();
		};
		window.addEventListener('online', syncOnline);
		window.addEventListener('offline', syncOnline);
		window.addEventListener('focus', syncSharedUrl);
		window.addEventListener('popstate', handlePopState);
		document.addEventListener('visibilitychange', syncVisibility);
		document.addEventListener('visibilitychange', syncSharedUrl);
		syncOnline();
		syncVisibility();
		void checkSharedUrlAction();
		const handleOutsidePointerDown = (event: PointerEvent) => {
			const target = event.target as Node | null;
			if (!target) return;
			if (searchWrapEl && !searchWrapEl.contains(target)) {
				if (searchFocused || suggestionsOpen || searchPreviewBase !== null) {
					searchFocused = false;
					suggestionsOpen = false;
					activeSuggestion = -1;
					restoreSearchPreview();
				}
				if (searchInputEl && document.activeElement === searchInputEl) searchInputEl.blur();
			}
		};
		document.addEventListener('pointerdown', handleOutsidePointerDown, true);
		loadSearchHistory();
		loadUpdateLocalState();
		void connect();
		const pollTimer = setInterval(() => void pollPlayback(), 3000);
		// Presence arrives over `party://presence`; this low-frequency poll is only a safety net.
		const presenceTimer = setInterval(() => void pollPresence(), 5000);
		const powerTimer = setInterval(() => {
			if (!document.hidden && workspace === 'settings') void refreshPowerStatus();
		}, 30000);
		void pollPresence();
		const tickTimer = setInterval(() => {
			if (anchorRunning) clockNow = Date.now();
		}, 250);
		return () => {
			disposed = true;
			desktopQuery.removeEventListener('change', syncDesktopLayout);
			window.removeEventListener('online', syncOnline);
			window.removeEventListener('offline', syncOnline);
			window.removeEventListener('focus', syncSharedUrl);
			window.removeEventListener('popstate', handlePopState);
			document.removeEventListener('visibilitychange', syncVisibility);
			document.removeEventListener('visibilitychange', syncSharedUrl);
			document.removeEventListener('pointerdown', handleOutsidePointerDown, true);
			if (supportRefreshTimer) clearTimeout(supportRefreshTimer);
			clearInterval(pollTimer);
			clearInterval(presenceTimer);
			clearInterval(powerTimer);
			clearInterval(tickTimer);
			if (awaitTimer) clearTimeout(awaitTimer);
			if (volumeTimer) clearTimeout(volumeTimer);
			if (waveformTimer) clearInterval(waveformTimer);
			if (suggestTimer) clearTimeout(suggestTimer);
			if (lyricsManualScrollTimer) clearTimeout(lyricsManualScrollTimer);
			if (updateAutoTimer) clearTimeout(updateAutoTimer);
			if (qualityFlushTimer) clearTimeout(qualityFlushTimer);
			if (collectionQueryTimer) clearTimeout(collectionQueryTimer);
			if (collectionRefreshTimer) clearTimeout(collectionRefreshTimer);
			if (collectionMetadataFlushTimer) clearTimeout(collectionMetadataFlushTimer);
			collectionMetadataFlushTimer = undefined;
			pendingCollectionMetadataTracks = new Map();
			deferredCollectionProgress = null;
			qualityFlushTimer = undefined;
			qualityObserver?.disconnect();
			qualityObserver = null;
			cancelScheduledLoadMore();
			unlistenEvents?.();
			unlistenEvents = null;
		};
	});

	$effect(() => {
		const id = current?.playback_id ?? null;
		if (waveformTimer) {
			clearInterval(waveformTimer);
			waveformTimer = undefined;
		}
		waveform = null;
		if (!id) return;
		void refreshWaveform(id);
		waveformTimer = setInterval(() => {
			if (waveformTerminalFor(id)) {
				if (waveformTimer) clearInterval(waveformTimer);
				waveformTimer = undefined;
				return;
			}
			void refreshWaveform(id);
		}, 1000);
		return () => {
			if (waveformTimer) {
				clearInterval(waveformTimer);
				waveformTimer = undefined;
			}
		};
	});

	$effect(() => {
		const key = current ? `${current.playback_id}:${current.provider}:${current.source_id}` : null;
		if (key === lyricsTrackKey) return;
		lyricsSeq += 1;
		lyricsTrackKey = key;
		lyrics = null;
		lyricsError = null;
		lyricsLoading = false;
		resumeLyricsAutoFollow();
		if (expandedOpen && lyricsExpanded && current) void ensureLyrics();
	});

	$effect(() => {
		const activeIndex = lyricsActiveIndex;
		const container = lyricsListEl;
		if (
			!expandedOpen ||
			!lyricsExpanded ||
			!lyricsAutoFollow ||
			!lyrics ||
			lyrics.status !== 'synced' ||
			activeIndex < 0 ||
			!container
		) {
			return;
		}
		const line = container.querySelector<HTMLElement>(`[data-lyric-index="${activeIndex}"]`);
		if (!line) return;
		const maxScroll = Math.max(0, container.scrollHeight - container.clientHeight);
		const targetTop = Math.max(0, Math.min(maxScroll, line.offsetTop - container.clientHeight / 3));
		const lineTop = line.offsetTop;
		const lineBottom = lineTop + line.offsetHeight;
		const viewTop = container.scrollTop;
		const viewBottom = viewTop + container.clientHeight;
		if (
			lineTop < viewTop ||
			lineBottom > viewBottom ||
			Math.abs(container.scrollTop - targetTop) > 4
		) {
			container.scrollTo({ top: targetTop, behavior: 'smooth' });
		}
	});

	$effect(() => {
		if (!expandedOpen || !lyricsExpanded || !lyricsAutoFollow || lyrics?.status !== 'plain') return;
		const container = lyricsListEl;
		if (!container || typeof requestAnimationFrame !== 'function') return;
		let frame = 0;
		let cancelled = false;
		const step = () => {
			if (cancelled || disposed) return;
			if (!expandedOpen || !lyricsExpanded || !lyricsAutoFollow || lyrics?.status !== 'plain') {
				return;
			}
			const position = displayPosition;
			const duration = durationSecs;
			if (position != null && duration != null && duration > 0) {
				const ratio = clamp01(position / duration);
				const maxScroll = Math.max(0, container.scrollHeight - container.clientHeight);
				const target = maxScroll * ratio;
				const delta = target - container.scrollTop;
				if (Math.abs(delta) > 0.25) {
					container.scrollTop += delta * 0.12;
				}
			}
			frame = requestAnimationFrame(step);
		};
		frame = requestAnimationFrame(step);
		return () => {
			cancelled = true;
			if (frame) cancelAnimationFrame(frame);
		};
	});

	$effect(() => {
		const url = lanScreenUrl;
		if (url === lanQrRequestedUrl) return;
		lanQrRequestedUrl = url;
		if (!url) {
			lanScreenQr = null;
			return;
		}
		lanScreenQr = { url, svg: null, error: null };
		void makeQrSvg(url)
			.then((svg) => {
				if (!disposed && lanQrRequestedUrl === url) {
					lanScreenQr = { url, svg, error: null };
				}
			})
			.catch((err) => {
				if (!disposed && lanQrRequestedUrl === url) {
					lanScreenQr = { url, svg: null, error: errorMessage(err) };
				}
			});
	});

	$effect(() => {
		const url = publicScreenUrl;
		if (url === publicQrRequestedUrl) return;
		publicQrRequestedUrl = url;
		if (!url) {
			publicScreenQr = null;
			return;
		}
		publicScreenQr = { url, svg: null, error: null };
		void makeQrSvg(url)
			.then((svg) => {
				if (!disposed && publicQrRequestedUrl === url) {
					publicScreenQr = { url, svg, error: null };
				}
			})
			.catch((err) => {
				if (!disposed && publicQrRequestedUrl === url) {
					publicScreenQr = { url, svg: null, error: errorMessage(err) };
				}
			});
	});

	$effect(() => {
		const url = usingPublicInvite ? publicUrl : '';
		const provided = usingPublicInvite ? (runtime?.public_qr_svg ?? '') : '';
		if (!url || provided) {
			const changed = publicInviteQrRequestedUrl !== null || publicInviteQr !== null;
			publicInviteQrRequestedUrl = null;
			if (changed) publicInviteQr = null;
			return;
		}
		if (url === publicInviteQrRequestedUrl) return;
		publicInviteQrRequestedUrl = url;
		publicInviteQr = { url, svg: null, error: null };
		void makeQrSvg(url)
			.then((svg) => {
				if (!disposed && publicInviteQrRequestedUrl === url) {
					publicInviteQr = { url, svg, error: null };
				}
			})
			.catch((err) => {
				if (!disposed && publicInviteQrRequestedUrl === url) {
					publicInviteQr = { url, svg: null, error: errorMessage(err) };
				}
			});
	});

	function waveformTerminalFor(playbackId: string): boolean {
		return Boolean(
			waveform &&
			waveform.playback_id === playbackId &&
			(waveform.ready || waveform.status === 'unavailable')
		);
	}

	async function refreshWaveform(playbackId: string) {
		try {
			const next = await getCurrentWaveform();
			if (disposed || current?.playback_id !== playbackId) return;
			if (next.playback_id && next.playback_id !== playbackId) return;
			waveform = next;
			if (waveformTerminalFor(playbackId) && waveformTimer) {
				clearInterval(waveformTimer);
				waveformTimer = undefined;
			}
		} catch {
			// Waveform is optional; keep polling until the backend reports a state.
		}
	}

	async function connect() {
		if (!unlistenEvents) {
			try {
				const stop = await subscribePartyEvents({
					onState: (next) => {
						if (!disposed) snapshot = next;
					},
					onPlayback: (next) => {
						// While a seek is in flight the local anchor is optimistic; ignore backend
						// playback snapshots (they still describe the old position) until it settles.
						if (!disposed && !seekBusy) applyPlayback(next);
					},
					onRuntime: (next) => {
						if (!disposed) runtime = next;
					},
					onPresence: (next) => {
						if (disposed) return;
						presence = next;
						presenceAvailable = true;
					},
					onInsights: (next) => {
						if (disposed) return;
						mergeInsights(next);
					},
					onNotice: (notice) => {
						if (disposed) return;
						const message = typeof notice?.message === 'string' ? notice.message.trim() : '';
						if (!message) return;
						if (handleUpdateInstalledNotice(message)) return;
						if (notice.level === 'error') {
							const friendly = noticeToPlaybackError(message);
							if (friendly) {
								const lower = message.toLowerCase();
								const mentionsYoutube = lower.includes('youtube');
								const mentionsSoundcloud = lower.includes('soundcloud');
								const providerMismatch =
									(mentionsYoutube && current?.provider !== 'youtube') ||
									(mentionsSoundcloud && current?.provider !== 'soundcloud');
								if (!providerMismatch) {
									lastPlaybackError = friendly;
									playbackErrorDismissed = false;
								}
							}
							const title = noticeToastTitle(message, 'Action failed');
							toasts.push('error', title, title === message ? undefined : message);
						} else if (notice.level === 'warning') {
							if (/preferred(?:\s+guest)?\s+port|port\s+\d+\s+is\s+unavailable/i.test(message)) {
								return;
							}
							const title = noticeToastTitle(message, 'Action needed');
							toasts.push('warning', title, title === message ? undefined : message);
						}
						// Informational notices are low-value chatter; status panels and the
						// notification center already surface them durably.
					},
					onWaveform: (next) => {
						if (disposed) return;
						if (!next.playback_id || next.playback_id === current?.playback_id) {
							waveform = next;
							if (
								next.playback_id &&
								(next.ready || next.status === 'unavailable') &&
								waveformTimer
							) {
								clearInterval(waveformTimer);
								waveformTimer = undefined;
							}
						}
					},
					onHistory: (next) => {
						if (disposed) return;
						history = sortHistoryNewestFirst(
							Array.isArray(next) ? next : historyFromSnapshot(snapshot?.history)
						);
					},
					onProviderHealth: (next) => {
						if (disposed) return;
						applyProviderHealth(next);
					},
					onCollection: (next) => {
						if (!disposed) applyCollectionSnapshot(next);
					},
					onCollectionProgress: (next) => {
						if (!disposed) applyCollectionProgress(next);
					},
					onCollectionMetadata: (next) => {
						if (!disposed) applyCollectionMetadataDelta(next);
					},
					onNotifications: (next) => {
						if (!disposed) notifications = normalizeNotificationState(next);
					},
					onNotificationToast: (toast) => {
						if (disposed) return;
						if (typeof document !== 'undefined' && document.visibilityState !== 'visible') {
							return;
						}
						if (
							notificationPreferences.master_muted ||
							notificationPreferences[toast.category] === false
						) {
							return;
						}
						if (!isNotificationToastWorthy(toast)) return;
						const tone = toast.tone === 'success' || toast.tone === 'warning' ? toast.tone : 'info';
						toasts.push(tone, toast.title || 'Notification', toast.detail || undefined);
					},
					onFollowedArtists: (next) => {
						if (disposed) return;
						applyFollowedArtists(next);
					}
				});
				if (disposed) {
					stop();
					return;
				}
				unlistenEvents = stop;
			} catch {
				// Event bridge unavailable — bootstrap below reports a friendly error.
			}
		}
		if (disposed) return;
		await bootstrap();
	}

	function parseVersionParts(value: string | null | undefined): number[] | null {
		if (!value) return null;
		const cleaned = value.trim().replace(/^v/i, '').split(/[-+]/)[0] ?? '';
		if (!/^\d+(?:\.\d+)*$/.test(cleaned)) return null;
		const parts = cleaned.split('.').map((part) => Number(part));
		return parts.every((part) => Number.isFinite(part)) ? parts : null;
	}

	function isVersionAtLeast(
		current: string | null | undefined,
		target: string | null | undefined
	): boolean | null {
		const currentParts = parseVersionParts(current);
		const targetParts = parseVersionParts(target);
		if (!currentParts || !targetParts) return null;
		const length = Math.max(currentParts.length, targetParts.length);
		for (let index = 0; index < length; index += 1) {
			const left = currentParts[index] ?? 0;
			const right = targetParts[index] ?? 0;
			if (left > right) return true;
			if (left < right) return false;
		}
		return true;
	}

	function formatVersionLabel(version: string): string {
		const clean = version.trim().replace(/^v/i, '');
		return clean ? `v${clean}` : version.trim();
	}

	function sanitizeDevBranch(value: string | null | undefined): string | null {
		if (typeof value !== 'string') return null;
		const clean = value
			.replace(/[\u0000-\u001f\u007f]+/g, ' ')
			.replace(/\s+/g, ' ')
			.trim();
		if (!clean || clean.length > 120 || clean.toLowerCase() === 'head') return null;
		if (clean.startsWith('/') || clean.startsWith('\\') || /^[A-Za-z]:[\\/]/.test(clean)) {
			return null;
		}
		if (clean.includes('..') && /[\\/]/.test(clean)) return null;
		const short = clean.length > 40 ? `${clean.slice(0, 39).trimEnd()}…` : clean;
		return `dev · ${short}`;
	}

	function sanitizeDevCommit(value: string | null | undefined): string | null {
		if (typeof value !== 'string') return null;
		const clean = value.trim().toLowerCase();
		if (!/^[0-9a-f]{7,40}$/.test(clean)) return null;
		return clean.slice(0, 7);
	}

	function noticeToastTitle(message: string, fallback: string): string {
		const firstLine = message.split(/\r?\n/)[0]?.replace(/\s+/g, ' ').trim() ?? '';
		if (!firstLine) return fallback;
		if (firstLine.length <= 64) return firstLine;
		return fallback;
	}

	function isNotificationToastWorthy(toast: {
		category: NotificationCategoryKey;
		title: string;
		detail: string;
	}): boolean {
		const title = (toast.title ?? '').trim().toLowerCase();
		const detail = (toast.detail ?? '').trim().toLowerCase();
		if (toast.category === 'queue') return true;
		if (toast.category === 'likes') return false;
		if (toast.category === 'skip_votes') {
			if (
				title.includes('passed') ||
				title.includes('rejected') ||
				title.includes('expired') ||
				detail.includes('expired')
			) {
				return false;
			}
			return (
				title.includes('opened') ||
				detail.includes('wants to skip') ||
				detail.includes('voting is open')
			);
		}
		if (toast.category === 'guest_presence') {
			return (
				title.includes('join request') ||
				title.includes('join requested') ||
				detail.includes('wants to join')
			);
		}
		return false;
	}

	function applyBackendUpdateState(state: UpdateState) {
		const dismissed =
			typeof state.dismissed_tag === 'string' && state.dismissed_tag.trim()
				? state.dismissed_tag.trim()
				: null;
		updateDismissedTag = dismissed;
		try {
			if (dismissed) localStorage.setItem(UPDATE_DISMISSED_TAG_KEY, dismissed);
			else localStorage.removeItem(UPDATE_DISMISSED_TAG_KEY);
		} catch {
			// Ignore storage failures.
		}
		if (
			typeof state.last_checked_at_secs === 'number' &&
			Number.isFinite(state.last_checked_at_secs) &&
			state.last_checked_at_secs > 0
		) {
			updateLastCheckedAt = state.last_checked_at_secs * 1000;
		}
	}

	function clearStoredUpdateAvailability(installedVersion?: string | null) {
		const installed = installedVersion ?? appInfo?.version;
		if (updateStatus && installed) {
			const reconciled = reconcileUpdateStatusWithVersion(updateStatus, installed);
			if (reconciled.update_available) {
				updateStatus = reconciled;
				return;
			}
		}
		updateStatus = null;
		updateLastCheckedAt = null;
		updateDismissedTag = null;
		try {
			localStorage.removeItem(UPDATE_STATE_KEY);
			localStorage.removeItem(UPDATE_LAST_CHECK_KEY);
			localStorage.removeItem(UPDATE_DISMISSED_TAG_KEY);
		} catch {
			// Ignore storage failures.
		}
	}

	function reconcileUpdateStatusWithVersion(
		status: UpdateStatus,
		installedVersion: string
	): UpdateStatus {
		const target = status.latest_version ?? status.latest_tag;
		const targetReached = target ? isVersionAtLeast(installedVersion, target) : null;
		const versionChanged = status.current_version !== installedVersion;
		const stale = targetReached === true || (versionChanged && targetReached === null);
		if (!stale) {
			return versionChanged ? { ...status, current_version: installedVersion } : status;
		}
		return {
			...status,
			current_version: installedVersion,
			update_available: false,
			latest_version: null,
			latest_tag: null,
			release_url: null,
			published_at: null,
			notes: null,
			download_url: null,
			download_label: null,
			download_asset_name: null,
			download_asset_sha256: null,
			download_asset_size: null
		};
	}

	function reconcileLocalUpdateState(installedVersion: string) {
		if (!updateStatus) return;
		const reconciled = reconcileUpdateStatusWithVersion(updateStatus, installedVersion);
		if (reconciled === updateStatus) return;
		updateStatus = reconciled;
		if (!reconciled.update_available && !reconciled.latest_tag && !reconciled.latest_version) {
			try {
				localStorage.removeItem(UPDATE_STATE_KEY);
				localStorage.removeItem(UPDATE_LAST_CHECK_KEY);
				localStorage.removeItem(UPDATE_DISMISSED_TAG_KEY);
			} catch {
				// Ignore storage failures.
			}
			updateLastCheckedAt = null;
			updateDismissedTag = null;
		} else {
			try {
				localStorage.setItem(UPDATE_STATE_KEY, JSON.stringify(reconciled));
			} catch {
				// Ignore storage failures.
			}
		}
	}

	function handleUpdateInstalledNotice(message: string): boolean {
		const text = message.trim();
		if (!text) return false;
		const versionMatch =
			/\b(?:updated|upgraded|update installed)\b[^0-9]{0,24}(v?\d+(?:\.\d+)+(?:[-+][0-9A-Za-z.-]+)?)/i.exec(
				text
			);
		const looksLikeUpdate =
			Boolean(versionMatch) ||
			/\b(?:application|app|party player)\s+(?:was\s+)?updated\b|\bupdate installed\b/i.test(text);
		if (!looksLikeUpdate) return false;
		const version = versionMatch?.[1] ?? null;
		const installed = version?.replace(/^v/i, '') ?? appInfo?.version;
		if (updateInstalledNoticeShown) {
			clearStoredUpdateAvailability(installed);
			return true;
		}
		updateInstalledNoticeShown = true;
		const title = version ? `Updated to ${formatVersionLabel(version)}` : 'Application updated';
		toasts.success(title, version ? undefined : text);
		clearStoredUpdateAvailability(installed);
		return true;
	}

	async function syncInstalledUpdateNotice() {
		if (updateNoticeChecked) return;
		updateNoticeChecked = true;
		let installedVersion: string | null = null;
		try {
			installedVersion = await takeUpdateInstalledNotification();
		} catch {
			// Older backend builds may not expose the command; the notice event still works.
			return;
		}
		if (disposed || !installedVersion || typeof installedVersion !== 'string') return;
		const clean = installedVersion.trim();
		if (!clean) return;
		if (updateInstalledNoticeShown) {
			clearStoredUpdateAvailability(clean);
			return;
		}
		updateInstalledNoticeShown = true;
		toasts.success(`Updated to ${formatVersionLabel(clean)}`);
		clearStoredUpdateAvailability(clean);
	}

	function loadUpdateLocalState() {
		if (typeof localStorage === 'undefined') return;
		try {
			const raw = localStorage.getItem(UPDATE_STATE_KEY);
			if (raw) {
				const parsed = JSON.parse(raw) as Partial<UpdateStatus> | null;
				if (
					parsed &&
					typeof parsed.current_version === 'string' &&
					typeof parsed.target === 'string' &&
					typeof parsed.update_available === 'boolean'
				) {
					updateStatus = {
						current_version: parsed.current_version,
						target: parsed.target,
						latest_version:
							typeof parsed.latest_version === 'string' ? parsed.latest_version : null,
						latest_tag: typeof parsed.latest_tag === 'string' ? parsed.latest_tag : null,
						update_available: parsed.update_available,
						release_url: typeof parsed.release_url === 'string' ? parsed.release_url : null,
						published_at: typeof parsed.published_at === 'string' ? parsed.published_at : null,
						notes: typeof parsed.notes === 'string' ? parsed.notes : null,
						download_url: typeof parsed.download_url === 'string' ? parsed.download_url : null,
						download_label:
							typeof parsed.download_label === 'string' ? parsed.download_label : null,
						download_asset_name:
							typeof parsed.download_asset_name === 'string' ? parsed.download_asset_name : null,
						download_asset_sha256:
							typeof parsed.download_asset_sha256 === 'string'
								? parsed.download_asset_sha256
								: null,
						download_asset_size:
							typeof parsed.download_asset_size === 'number' ? parsed.download_asset_size : null,
						install_method:
							parsed.install_method === 'desktop-updater' || parsed.install_method === 'android-apk'
								? parsed.install_method
								: 'none',
						updater_error: typeof parsed.updater_error === 'string' ? parsed.updater_error : null,
						checked_at_secs: typeof parsed.checked_at_secs === 'number' ? parsed.checked_at_secs : 0
					};
				}
			}
			const last = Number(localStorage.getItem(UPDATE_LAST_CHECK_KEY));
			if (Number.isFinite(last) && last > 0) updateLastCheckedAt = last;
			updateDismissedTag = localStorage.getItem(UPDATE_DISMISSED_TAG_KEY);
		} catch {
			// Stored update metadata is a convenience cache only.
		}
	}

	function persistUpdateStatus(status: UpdateStatus) {
		updateStatus = status;
		updateLastCheckedAt = Date.now();
		try {
			localStorage.setItem(UPDATE_STATE_KEY, JSON.stringify(status));
			localStorage.setItem(UPDATE_LAST_CHECK_KEY, String(updateLastCheckedAt));
		} catch {
			// Storage may be unavailable; the in-memory status remains usable.
		}
	}

	function formatUpdateCheckTime(timestampMs: number): string {
		try {
			return new Intl.DateTimeFormat(undefined, {
				dateStyle: 'medium',
				timeStyle: 'short'
			}).format(new Date(timestampMs));
		} catch {
			return new Date(timestampMs).toLocaleString();
		}
	}

	function scheduleAutomaticUpdateCheck() {
		if (disposed || autoUpdateCheckStarted) return;
		autoUpdateCheckStarted = true;
		if (updateAutoTimer) clearTimeout(updateAutoTimer);
		updateAutoTimer = setTimeout(() => {
			updateAutoTimer = undefined;
			if (!disposed) void checkForUpdates(false);
		}, 1500);
	}

	async function checkForUpdates(manual = true) {
		if (updateChecking || updateInstalling) return;
		updateChecking = true;
		if (manual) updateError = null;
		try {
			const status = await checkForUpdate();
			if (disposed) return;
			const installedVersion = appInfo?.version ?? status.current_version;
			const reconciled = reconcileUpdateStatusWithVersion(status, installedVersion);
			persistUpdateStatus(reconciled);
			updateError = null;
			if (manual) {
				if (reconciled.update_available) {
					toasts.info(
						`Party Player ${reconciled.latest_tag ?? reconciled.latest_version ?? 'update'} is available`,
						`You're on ${formatVersionLabel(reconciled.current_version)}.`
					);
				} else {
					const latest = reconciled.latest_version ?? reconciled.current_version;
					toasts.success(
						'You are up to date',
						latest ? `Party Player ${formatVersionLabel(latest)} is the latest release.` : undefined
					);
				}
			}
		} catch (err) {
			if (disposed) return;
			if (manual) {
				const message = errorMessage(err);
				updateError = message;
				toasts.error("Couldn't check for updates", message);
			}
		} finally {
			if (!disposed) updateChecking = false;
		}
	}

	function dismissUpdateBanner() {
		const tag = updateStatus?.latest_tag;
		if (!tag) return;
		updateDismissedTag = tag;
		try {
			localStorage.setItem(UPDATE_DISMISSED_TAG_KEY, tag);
		} catch {
			// Ignore storage failures.
		}
		void setUpdateBannerDismissed(tag).catch(() => {
			// Local storage remains a fallback for older backend builds.
		});
	}

	async function openStoredUpdateUrl(url: string | null | undefined) {
		if (!url) return;
		try {
			await openUpdateUrl(url);
		} catch (err) {
			toasts.error("Couldn't open the link", errorMessage(err));
		}
	}

	function handleUpdateEvent(event: UpdateEvent) {
		switch (event.event) {
			case 'started':
				updateProgress = { downloaded: 0, total: event.content_length ?? null };
				break;
			case 'progress':
				updateProgress = {
					downloaded: (updateProgress?.downloaded ?? 0) + event.chunk_length,
					total: updateProgress?.total ?? null
				};
				break;
			case 'finished':
				if (updateProgress) {
					updateProgress = {
						downloaded: updateProgress.downloaded,
						total: updateProgress.total ?? updateProgress.downloaded
					};
				}
				break;
			case 'installing':
			case 'permission_required':
				break;
		}
	}

	async function installUpdate() {
		if (!updateStatus || updateInstalling || updateChecking) return;
		if (updateStatus.install_method === 'none') {
			await openStoredUpdateUrl(updateStatus.download_url ?? updateStatus.release_url);
			return;
		}
		updateInstalling = true;
		updateProgress = null;
		updateError = null;
		try {
			const pendingTarget = (updateStatus.latest_version ?? updateStatus.latest_tag ?? '')
				.trim()
				.replace(/^v/i, '');
			if (updateStatus.install_method === 'android-apk') {
				const url = updateStatus.download_url;
				const sha256 = updateStatus.download_asset_sha256;
				const version = updateStatus.latest_version ?? updateStatus.latest_tag ?? '';
				if (!url || !sha256 || !version) {
					throw new Error('The release manifest is missing the Android update details.');
				}
				if (!pendingTarget) {
					throw new Error('The release manifest is missing the update version.');
				}
				await markUpdateInstallStarted(pendingTarget);
				const result = await downloadAndInstallAndroidUpdate(
					url,
					sha256,
					version,
					handleUpdateEvent
				);
				if (result === 'permission_required') {
					toasts.info(
						'Allow installs from Party Player',
						'Enable "Install unknown apps", then return to Party Player to continue.'
					);
				} else {
					toasts.info('Android installer opened', 'Confirm the update in the system dialog.');
				}
			} else {
				if (!pendingTarget) {
					throw new Error('The release manifest is missing the update version.');
				}
				await markUpdateInstallStarted(pendingTarget);
				await installSelfUpdate(handleUpdateEvent);
			}
		} catch (err) {
			const message = errorMessage(err);
			updateError = message;
			toasts.error("Couldn't install the update", message);
		} finally {
			if (!disposed) {
				updateInstalling = false;
				updateProgress = null;
			}
		}
	}

	async function bootstrap() {
		booting = true;
		followedArtistsLoading = true;
		try {
			const [
				snap,
				audio,
				rt,
				settings,
				insights,
				persistedHistory,
				health,
				collectionSnapshot,
				notificationSnapshot,
				info,
				updateStateSnapshot,
				supportPromptSnapshot,
				followedSnapshot
			] = await Promise.all([
				getSnapshot(),
				getPlaybackStatus(),
				getRuntimeStatus(),
				getSettings().catch(() => null),
				getTrackInsights().catch(() => null),
				getHistory().catch(() => null),
				getProviderHealth().catch(() => null),
				getCollection().catch(() => null),
				getNotifications().catch(() => null),
				getAppInfo().catch(() => null),
				getUpdateState().catch(() => null),
				getSupportPromptState().catch(() => null),
				getFollowedArtists().catch(() => null)
			]);
			if (disposed) return;
			snapshot = snap;
			applyPlayback(audio);
			runtime = rt;
			if (settings) appSettings = settings;
			if (followedSnapshot) applyFollowedArtists(followedSnapshot);
			if (supportPromptSnapshot) supportPromptState = supportPromptSnapshot;
			supportPromptLoaded = true;
			supportRefreshLastAt = Date.now();
			if (notificationSnapshot) notifications = normalizeNotificationState(notificationSnapshot);
			if (insights) mergeInsights(insights);
			if (collectionSnapshot) applyCollectionSnapshot(collectionSnapshot);
			else collectionLoading = false;
			history = sortHistoryNewestFirst(
				Array.isArray(persistedHistory) ? persistedHistory : historyFromSnapshot(snap.history)
			);
			if (health) applyProviderHealth(health, { announce: false });
			if (updateStateSnapshot) applyBackendUpdateState(updateStateSnapshot);
			if (info) {
				appInfo = info;
				reconcileLocalUpdateState(info.version);
			}
			bootError = null;
		} catch (err) {
			if (!disposed) bootError = errorMessage(err);
		} finally {
			if (!disposed) {
				booted = true;
				booting = false;
				followedArtistsLoading = false;
				supportPromptLoaded = true;
				void syncInstalledUpdateNotice();
				scheduleAutomaticUpdateCheck();
			}
		}
	}

	async function pollPlayback() {
		if (!booted || bootError || polling || audioBusy || skipBusy || moderateBusy || document.hidden)
			return;
		polling = true;
		const seekSeqAtStart = seekSeq;
		const startedDuringSeek = seekBusy;
		const volumeSeqAtStart = volumeCommitSeq;
		const volumeDirtyAtStart = volumeDirty;
		try {
			const status = await getPlaybackStatus();
			if (
				!disposed &&
				!bootError &&
				!startedDuringSeek &&
				!seekBusy &&
				seekSeq === seekSeqAtStart &&
				!volumeDirtyAtStart &&
				volumeCommitSeq === volumeSeqAtStart
			) {
				applyPlayback(status);
			}
		} catch {
			// Transient IPC error — retry on the next tick.
		} finally {
			polling = false;
		}
	}

	async function pollPresence() {
		if (disposed || document.hidden) return;
		try {
			const next = await getPresence();
			if (disposed) return;
			presence = next;
			presenceAvailable = true;
		} catch {
			if (!disposed) {
				// Graceful fallback: everyone offline except the host (forced online below).
				presence = [];
				presenceAvailable = false;
			}
		}
	}

	function applyPlayback(status: PlaybackStatus, options: { keepVolume?: boolean } = {}) {
		playback = status;
		if (!volumeDirty && !options.keepVolume) volume = clamp01(status.volume);
		anchorPos =
			typeof status.position_secs === 'number' && Number.isFinite(status.position_secs)
				? status.position_secs
				: null;
		anchorAt = Date.now();
		clockNow = anchorAt;
		anchorRunning = Boolean(status.playing && !status.paused);
		if (status.playing) awaitingAudio = false;
	}

	// -----------------------------------------------------------------------
	// Playback actions
	// -----------------------------------------------------------------------

	async function togglePlayback() {
		if (audioBusy || !playback?.playing) return;
		const resuming = playback.paused;
		audioBusy = true;
		try {
			const status = resuming ? await resumePlayback() : await pausePlayback();
			if (!disposed) applyPlayback(status);
		} catch (err) {
			toasts.error(resuming ? "Couldn't resume the music" : "Couldn't pause the music", err);
		} finally {
			audioBusy = false;
		}
	}

	async function toggleLikeCurrent() {
		if (likeBusy || !current) return;
		likeBusy = true;
		const playbackId = current.playback_id;
		try {
			const next = await toggleCurrentLike();
			if (disposed) return;
			snapshot = next;
			const hostId = next.members?.find((member) => member.is_host)?.participant ?? null;
			const latest = next.current_playback;
			const liked = Boolean(hostId && latest?.liked_by?.includes(hostId));
			const likeCount =
				typeof latest?.like_count === 'number' && Number.isFinite(latest.like_count)
					? Math.max(0, latest.like_count)
					: Array.isArray(latest?.liked_by)
						? latest.liked_by.length
						: 0;
			if (latest?.playback_id === playbackId) {
				history = history.map((entry) =>
					entry.playback_id === playbackId ? { ...entry, liked, like_count: likeCount } : entry
				);
			}
		} catch (err) {
			if (!disposed) toasts.error("Couldn't update like", err);
		} finally {
			if (!disposed) likeBusy = false;
		}
	}

	function skipOutcomeLabel(outcome: SkipView['outcome']): string {
		switch (outcome) {
			case 'open':
				return 'Open';
			case 'passed':
				return 'Passed';
			case 'rejected':
				return 'Rejected';
			default:
				return 'Expired';
		}
	}

	async function skipAction() {
		if (skipBusy || !current) return;
		if (currentSkip && !currentSkip.open) {
			toasts.error(
				'Skip vote closed',
				'The vote for this track is already closed. Use Remove / Moderate to force-skip.'
			);
			return;
		}
		if (currentSkip?.host_vote) {
			toasts.info('You already voted', 'Your ballot on this skip vote has already been recorded.');
			return;
		}
		skipBusy = true;
		try {
			snapshot = await requestSkipVote();
			// Skip state and outcomes are shown inline and in durable history; avoid toast echoes.
			void pollPlayback();
		} catch (err) {
			const lower = errorMessage(err).toLowerCase();
			if (lower.includes('already voted')) {
				toasts.info(
					'You already voted',
					'Your ballot on this skip vote has already been recorded.'
				);
			} else if (lower.includes('closed')) {
				toasts.error(
					'Skip vote closed',
					'The vote for this track is already closed. Use Remove / Moderate to force-skip.'
				);
			} else {
				toasts.error("Couldn't request a skip vote", err);
			}
		} finally {
			skipBusy = false;
		}
	}

	function requestModerateSkip() {
		if (!current || moderateBusy) return;
		confirmModerateSkip = true;
	}

	async function confirmModerateSkipAction() {
		if (moderateBusy || !current) return;
		moderateBusy = true;
		try {
			snapshot = await moderateSkipCurrent();
			confirmModerateSkip = false;
			toasts.info('Current track removed', 'Host override applied and recorded in the audit log.');
			void pollPlayback();
		} catch (err) {
			toasts.error("Couldn't remove the current track", err);
		} finally {
			moderateBusy = false;
		}
	}

	const SEEK_TIMEOUT_MS = 9000;

	function seekDisabledMessage(): string {
		if (!current) return 'Nothing is playing right now.';
		if (playback?.seekable === false) return 'Seek available once the track finishes downloading.';
		if (audioState === 'loading') return 'Seek available once audio starts.';
		if (skipBusy || moderateBusy) return 'Wait for the current action to finish.';
		if (awaitingAudio) return 'Seek available once audio starts.';
		if (durationSecs == null) return 'Seek is not available until the track duration is known.';
		return seekDisabledReason;
	}

	function notifySeekUnavailable() {
		toasts.info('Seeking unavailable', seekDisabledMessage());
	}

	async function seekTo(position: number) {
		if (!current || !playbackSeekAvailable) return;
		const playbackId = current.playback_id;
		const target = Math.max(0, durationSecs ? Math.min(position, durationSecs) : position);
		const previousAnchorPos = anchorPos;
		const previousAnchorAt = anchorAt;
		const previousAnchorRunning = anchorRunning;
		const replacingSeek = seekBusy;
		const seq = ++seekSeq;
		seekBusy = true;
		// Optimistically move the local playback clock so progress/lyrics keep moving immediately.
		anchorPos = target;
		anchorAt = Date.now();
		clockNow = anchorAt;
		anchorRunning = Boolean(playback?.playing && !playback.paused);
		let timedOut = false;
		let shouldResync = false;
		let timeoutHandle: ReturnType<typeof setTimeout> | undefined;
		try {
			const status = await Promise.race([
				seekPlayback(target),
				new Promise<never>((_, reject) => {
					timeoutHandle = setTimeout(() => {
						timedOut = true;
						reject(new Error('seek-timeout'));
					}, SEEK_TIMEOUT_MS);
				})
			]);
			if (disposed || seq !== seekSeq) return;
			applyPlayback(status);
		} catch (err) {
			if (!disposed && current?.playback_id === playbackId && seq === seekSeq) {
				const raw = errorMessage(err);
				if (!replacingSeek) {
					anchorPos = previousAnchorPos;
					anchorAt = previousAnchorAt;
					anchorRunning = previousAnchorRunning;
					clockNow = Date.now();
				}
				shouldResync = true;
				if (timedOut || /seek[- ]?timed out|timed? ?out/i.test(raw)) {
					toasts.error(
						"Couldn't move in the track",
						'The seek took too long and was cancelled. Playback kept going.'
					);
				} else if (/seek cancelled|seek superseded/i.test(raw)) {
					// A newer action superseded this seek; resync silently below.
				} else {
					toasts.error(
						"Couldn't move in the track",
						friendlySourceError(raw.replace(/^seek failed:\s*/i, ''), 'Try again in a moment.')
					);
				}
			}
		} finally {
			if (timeoutHandle) clearTimeout(timeoutHandle);
			if (seq === seekSeq) seekBusy = false;
			if (shouldResync && !disposed) void pollPlayback();
		}
	}

	function onVolumeInput(next: number) {
		volume = clamp01(next);
		volumeDirty = true;
		volumeErrorShownForGesture = false;
		scheduleVolumeCommit();
	}

	function commitVolume(): void {
		scheduleVolumeCommit(true);
	}

	function scheduleVolumeCommit(immediate = false) {
		if (immediate) {
			if (volumeTimer) {
				clearTimeout(volumeTimer);
				volumeTimer = undefined;
			}
			volumeFinalPending = true;
		}
		if (volumeInFlight) {
			volumeQueued = true;
			return;
		}
		const target = Math.round(clamp01(volume) * 100) / 100;
		if (!volumeDirty && target === volumeLastSentTarget) {
			if (immediate) {
				volumeFinalPending = false;
				volumeQueued = false;
			}
			return;
		}
		if (volumeTimer) return;
		const delay = immediate ? 0 : Math.max(0, VOLUME_THROTTLE_MS - (Date.now() - volumeLastSentAt));
		if (delay === 0) {
			void sendVolume();
			return;
		}
		volumeTimer = setTimeout(() => {
			volumeTimer = undefined;
			void sendVolume();
		}, delay);
	}

	async function sendVolume() {
		if (volumeInFlight) {
			volumeQueued = true;
			return;
		}
		if (volumeTimer) {
			clearTimeout(volumeTimer);
			volumeTimer = undefined;
		}
		const target = Math.round(clamp01(volume) * 100) / 100;
		const seq = ++volumeCommitSeq;
		volumeInFlight = true;
		volumeQueued = false;
		volumeFinalPending = false;
		volumeLastSentAt = Date.now();
		volumeLastSentTarget = target;
		volumeDirty = true;
		try {
			const status = await setPlaybackVolume(target);
			if (disposed) return;
			applyPlayback(status, { keepVolume: true });
			if (seq === volumeCommitSeq && !volumeQueued && Math.abs(volume - target) < 0.006) {
				volumeDirty = false;
				volume = clamp01(status.volume);
			}
		} catch (err) {
			if (disposed) return;
			if (seq === volumeCommitSeq) {
				if (!volumeQueued && Math.abs(volume - target) < 0.006) volumeDirty = false;
				if (!volumeErrorShownForGesture) {
					volumeErrorShownForGesture = true;
					toasts.error("Couldn't change the volume", err);
				}
			}
		} finally {
			volumeInFlight = false;
			if (!disposed) {
				if (volumeFinalPending) {
					volumeQueued = false;
					volumeFinalPending = false;
					const latestTarget = Math.round(clamp01(volume) * 100) / 100;
					if (volumeDirty || latestTarget !== volumeLastSentTarget) {
						volumeLastSentAt = 0;
						void sendVolume();
					}
				} else if (volumeQueued) {
					volumeQueued = false;
					scheduleVolumeCommit();
				}
			}
		}
	}

	function toggleMute() {
		if (volume > 0.005) {
			lastVolume = volume;
			volume = 0;
		} else {
			volume = clamp01(lastVolume || 0.7);
		}
		volumeDirty = true;
		volumeErrorShownForGesture = false;
		commitVolume();
	}

	async function shareInviteAction() {
		const url = displayedInviteUrl;
		if (!url) return;
		if (typeof navigator !== 'undefined' && typeof navigator.share === 'function') {
			try {
				await navigator.share({
					title: partyName,
					text: `Join ${partyName} on Party Player`,
					url
				});
				return;
			} catch (err) {
				if (err instanceof DOMException && err.name === 'AbortError') return;
			}
		}
		await copyText(url, usingPublicInvite ? 'Tunnel invite link' : 'LAN invite link');
	}

	async function changeAutoDjProfile(profile: AutoDjProfile, options: { quick?: boolean } = {}) {
		if (settingsBusy || appSettings?.auto_dj_profile === profile) return;
		settingsBusy = true;
		try {
			appSettings = await setAutoDjProfile(profile);
			if (profile !== 'off') lastAutoDjEnabledProfile = profile;
			if (options.quick) {
				if (profile === 'off') {
					toasts.info('Auto-DJ disabled — full tracks, no automatic mixes');
				} else {
					toasts.success('Auto-DJ enabled');
				}
			} else {
				toasts.success(
					'Auto-DJ updated',
					profile === 'smart'
						? 'Smart mix with the full transition panel enabled.'
						: profile === 'smooth'
							? 'Smooth fades and crossfades only.'
							: 'Auto-DJ disabled.'
				);
			}
			void refreshAfterTransitionChange();
			void refreshPlaybackState();
			if (transitionSheetOpen) void loadTransitionOptions();
		} catch (err) {
			toasts.error("Couldn't update Auto-DJ", err);
		} finally {
			settingsBusy = false;
		}
	}

	async function changeMixMode(mode: AutoDjMixMode) {
		if (settingsBusy || (appSettings?.mix_mode ?? 'balanced') === mode) return;
		settingsBusy = true;
		try {
			appSettings = await setMixMode(mode);
			if (transitionSheetOpen) void loadTransitionOptions();
			toasts.success(
				'Mix mode updated',
				mode === 'bold'
					? 'Bold prefers bigger effects when the safety gates pass.'
					: 'Balanced keeps effects conservative.'
			);
		} catch (err) {
			toasts.error("Couldn't update mix mode", err);
		} finally {
			settingsBusy = false;
		}
	}

	function disableAutoDj() {
		if (settingsBusy || autoDjProfile === 'off') return;
		void changeAutoDjProfile('off', { quick: true });
	}

	function toggleAutoDj() {
		if (settingsBusy) return;
		if (autoDjProfile === 'off') {
			void changeAutoDjProfile(lastAutoDjEnabledProfile, { quick: true });
		} else {
			disableAutoDj();
		}
	}

	async function updateSearchDurationFilter(enabled: boolean, minutes: number) {
		if (settingsBusy || !appSettings) return;
		const normalized = normalizeSearchDurationMinutes(minutes);
		settingsBusy = true;
		try {
			appSettings = await setSearchDurationFilter(enabled, normalized);
			toasts.success(
				'Search filter updated',
				appSettings.search_duration_filter_enabled
					? `Tracks ${normalized} min or longer and results with unknown duration are hidden.`
					: 'Duration filter disabled — all search results are shown.'
			);
		} catch (err) {
			toasts.error("Couldn't update search filter", err);
		} finally {
			settingsBusy = false;
		}
	}

	function toggleSearchDurationFilter() {
		if (!appSettings || settingsBusy) return;
		void updateSearchDurationFilter(
			!(appSettings.search_duration_filter_enabled ?? true),
			appSettings.search_duration_filter_minutes ?? 8
		);
	}

	function changeSearchDurationFilterMinutes(event: Event) {
		const input = event.currentTarget as HTMLInputElement;
		const parsed = Number(input.value);
		if (input.value.trim() === '' || !Number.isFinite(parsed)) {
			input.value = String(appSettings?.search_duration_filter_minutes ?? 8);
			return;
		}
		void updateSearchDurationFilter(appSettings?.search_duration_filter_enabled ?? true, parsed);
	}

	async function toggleReccoBeats() {
		if (settingsBusy || !appSettings) return;
		settingsBusy = true;
		try {
			appSettings = await setReccobeatsEnabled(!appSettings.reccobeats_enabled);
			toasts.success(
				appSettings.reccobeats_enabled ? 'ReccoBeats enabled' : 'ReccoBeats disabled',
				appSettings.reccobeats_enabled
					? 'Catalogue BPM/style enrichment is back on.'
					: 'Analysis now relies only on local models and DSP.'
			);
		} catch (err) {
			toasts.error("Couldn't update ReccoBeats", err);
		} finally {
			settingsBusy = false;
		}
	}

	async function updateNotificationPreferences(patch: Partial<NotificationPreferences>) {
		const current = appSettings;
		if (settingsBusy || !current) return;
		const next: NotificationPreferences = {
			...DEFAULT_NOTIFICATION_PREFERENCES,
			...(current.notifications ?? {}),
			queue: patch.queue ?? current.notifications?.queue ?? true,
			...patch
		};
		settingsBusy = true;
		try {
			const returned = await setNotificationPreferences(next);
			if (disposed) return;
			const base = returned && typeof returned === 'object' ? returned : current;
			const preferences: NotificationPreferences = {
				...DEFAULT_NOTIFICATION_PREFERENCES,
				...(returned?.notifications ?? next),
				queue: returned?.notifications?.queue ?? next.queue ?? true
			};
			appSettings = { ...base, notifications: preferences };
			if (patch.master_muted !== undefined) {
				toasts.success(preferences.master_muted ? 'Notifications muted' : 'Notifications unmuted');
			}
		} catch (err) {
			if (!disposed) toasts.error("Couldn't update notification preferences", err);
		} finally {
			if (!disposed) settingsBusy = false;
		}
	}

	function toggleNotificationCategory(key: NotificationCategoryKey) {
		if (settingsBusy || !appSettings) return;
		const patch: Partial<NotificationPreferences> = {
			[key]: !notificationPreferences[key]
		};
		void updateNotificationPreferences(patch);
	}

	// -----------------------------------------------------------------------
	// Host identity, analysis power policy, auto-fill and storage (spec 022)
	// -----------------------------------------------------------------------

	function hostValidationMessage(reason: 'empty' | 'too_long' | 'control'): string {
		if (reason === 'control') return t('settings.host.errorControl');
		if (reason === 'too_long') return t('settings.host.errorTooLong');
		return t('settings.host.errorEmpty');
	}

	async function saveHostIdentityAction() {
		if (hostIdentityBusy) return;
		hostIdentityError = null;
		const nameCheck = validateHostNameInput(hostNameDraft);
		if (!nameCheck.ok) {
			hostIdentityError = hostValidationMessage(nameCheck.reason);
			return;
		}
		hostIdentityBusy = true;
		try {
			const result = await setHostIdentity(nameCheck.value);
			if (disposed) return;
			const hasCompleteSettings =
				Boolean(result.settings) && typeof result.settings?.auto_dj_profile === 'string';
			const hasCompleteSnapshot =
				Boolean(result.snapshot) && Array.isArray(result.snapshot?.members);
			let nextSettings = result.settings ?? appSettings;
			let nextSnapshot = result.snapshot ?? snapshot;
			if (!hasCompleteSettings || !hasCompleteSnapshot) {
				const [settingsResult, snapshotResult] = await Promise.all([
					hasCompleteSettings
						? Promise.resolve(result.settings)
						: getSettings().catch(() => result.settings ?? null),
					hasCompleteSnapshot
						? Promise.resolve(result.snapshot)
						: getSnapshot().catch(() => result.snapshot ?? null)
				]);
				if (disposed) return;
				if (settingsResult) nextSettings = settingsResult;
				if (snapshotResult) nextSnapshot = snapshotResult;
			}
			if (nextSettings) {
				appSettings = {
					...nextSettings,
					host_name: nextSettings.host_name?.trim() || nameCheck.value,
					host_label: 'Host'
				};
			}
			if (nextSnapshot) {
				snapshot = {
					...nextSnapshot,
					host_label: 'Host',
					members: (nextSnapshot.members ?? []).map((member) =>
						member.is_host || member.participant === 'host'
							? { ...member, display_name: nameCheck.value }
							: member
					)
				};
			}
			hostNameDraft = nameCheck.value;
			hostIdentityDirty = false;
			hostIdentityError = null;
			toasts.success(
				t('settings.host.saved'),
				t('settings.host.savedDetail', { name: nameCheck.value, label: 'Host' })
			);
		} catch (err) {
			if (!disposed) {
				const message = errorMessage(err);
				hostIdentityError = message;
				toasts.error(t('settings.host.errorGeneric'), message);
			}
		} finally {
			if (!disposed) hostIdentityBusy = false;
		}
	}

	async function refreshPowerStatus() {
		if (powerStatusLoading) return;
		powerStatusLoading = true;
		try {
			const next = await getPowerStatus();
			if (disposed) return;
			powerStatus = next;
		} catch {
			if (!disposed) powerStatus = null;
		} finally {
			if (!disposed) powerStatusLoading = false;
		}
	}

	async function updatePauseAnalysisOnBattery(enabled: boolean) {
		if (pauseOnBatteryBusy || !appSettings) return;
		pauseOnBatteryBusy = true;
		try {
			const updated = await setPauseAnalysisOnBattery(enabled);
			if (disposed) return;
			const base = updated && typeof updated === 'object' ? updated : appSettings;
			appSettings = {
				...base,
				pause_analysis_on_battery: updated?.pause_analysis_on_battery ?? enabled
			};
			toasts.success(
				t('settings.analysis.updated'),
				enabled ? t('settings.analysis.updatedEnabled') : t('settings.analysis.updatedDisabled')
			);
			void refreshPowerStatus();
		} catch (err) {
			if (!disposed) toasts.error(t('settings.analysis.error'), err);
		} finally {
			if (!disposed) pauseOnBatteryBusy = false;
		}
	}

	function togglePauseAnalysisOnBattery() {
		if (!appSettings || pauseOnBatteryBusy) return;
		void updatePauseAnalysisOnBattery(!pauseAnalysisOnBattery);
	}

	async function toggleAutoFillEnabledAction() {
		if (autoFillBusy || !appSettings) return;
		const enabled = !autoFillEnabled;
		autoFillBusy = true;
		try {
			const updated = await setAutoFillEnabled(enabled);
			if (disposed) return;
			const base = updated && typeof updated === 'object' ? updated : appSettings;
			appSettings = { ...base, auto_fill_enabled: updated?.auto_fill_enabled ?? enabled };
			toasts.success(
				enabled ? t('settings.autofill.enabledToast') : t('settings.autofill.disabledToast'),
				enabled ? t('settings.autofill.enabledDetail') : t('settings.autofill.disabledDetail')
			);
		} catch (err) {
			if (!disposed) toasts.error(t('settings.autofill.error'), err);
		} finally {
			if (!disposed) autoFillBusy = false;
		}
	}

	async function requestAutoFillAction() {
		if (autoFillRequestBusy || !autoFillEnabled) return;
		autoFillRequestBusy = true;
		try {
			const next = await requestAutoFill();
			if (disposed) return;
			if (next && Array.isArray(next.pending_proposals)) {
				snapshot = next;
			} else {
				try {
					snapshot = await getSnapshot();
				} catch {
					// Keep the current snapshot if refresh fails.
				}
			}
			toasts.success(t('queue.addAutomaticallyAdded'));
			void refreshAfterTransitionChange();
			void refreshPlaybackState();
		} catch (err) {
			if (!disposed) toasts.error(t('queue.addAutomaticallyError'), errorMessage(err));
		} finally {
			if (!disposed) autoFillRequestBusy = false;
		}
	}

	async function loadStorageStats() {
		if (storageLoading) return;
		storageLoading = true;
		storageError = null;
		try {
			const next = await getStorageStats();
			if (disposed) return;
			if (next == null) {
				storageSupported = false;
				storageStats = null;
				return;
			}
			storageSupported = true;
			storageStats = next;
		} catch (err) {
			if (disposed) return;
			if (isUnsupportedCommandError(err)) {
				storageSupported = false;
				storageStats = null;
				storageError = null;
			} else {
				storageSupported = true;
				storageError = errorMessage(err);
			}
		} finally {
			if (!disposed) storageLoading = false;
		}
	}

	function openClearCacheConfirm(scope: CacheClearScope) {
		if (storageClearBusy) return;
		confirmClearScope = scope;
	}

	async function confirmClearCacheAction() {
		const scope = confirmClearScope;
		if (!scope || storageClearBusy) return;
		storageClearBusy = scope;
		try {
			await clearCache(scope);
			if (disposed) return;
			confirmClearScope = null;
			toasts.success(
				t('settings.storage.cleared', { scope: t(CACHE_SCOPE_LABEL_KEYS[scope]) }),
				t('settings.storage.clearedDetail')
			);
			await Promise.allSettled([loadStorageStats(), refreshAfterLibraryDataChange()]);
		} catch (err) {
			if (!disposed) {
				const message = isUnsupportedCommandError(err)
					? t('settings.storage.unavailable')
					: errorMessage(err);
				toasts.error(t('settings.storage.clearFailed'), message);
			}
		} finally {
			if (!disposed) storageClearBusy = null;
		}
	}

	async function exportLibraryAction() {
		if (storageExportBusy) return;
		storageExportBusy = true;
		try {
			const result = await exportLibrary(storageExportIncludePaths);
			if (disposed) return;
			if (result.cancelled) {
				toasts.info(t('settings.storage.exportCancelled'));
				return;
			}
			if (!result.ok) {
				toasts.error(t('settings.storage.exportFailed'), result.message ?? undefined);
				return;
			}
			toasts.success(
				t('settings.storage.exported'),
				result.path
					? t('settings.storage.exportedDetail', { path: result.path })
					: (result.message ?? undefined)
			);
		} catch (err) {
			if (!disposed) {
				const message = isUnsupportedCommandError(err)
					? t('settings.storage.unavailable')
					: errorMessage(err);
				toasts.error(t('settings.storage.exportFailed'), message);
			}
		} finally {
			if (!disposed) storageExportBusy = false;
		}
	}

	function openImportConfirm(mode: 'merge' | 'replace') {
		if (storageImportBusy) return;
		confirmImportMode = mode;
	}

	async function confirmImportAction() {
		const mode = confirmImportMode;
		if (!mode || storageImportBusy) return;
		storageImportBusy = true;
		try {
			const result = await importLibrary(mode);
			if (disposed) return;
			if (result.cancelled) {
				toasts.info(t('settings.storage.importCancelled'));
				return;
			}
			if (!result.ok) {
				toasts.error(t('settings.storage.importFailed'), result.message ?? undefined);
				return;
			}
			toasts.success(
				t('settings.storage.imported'),
				result.message ?? t('settings.storage.importedDetail')
			);
			await Promise.allSettled([refreshAfterLibraryDataChange(), loadStorageStats()]);
		} catch (err) {
			if (!disposed) {
				const message = isUnsupportedCommandError(err)
					? t('settings.storage.unavailable')
					: errorMessage(err);
				toasts.error(t('settings.storage.importFailed'), message);
			}
		} finally {
			if (!disposed) {
				storageImportBusy = false;
				confirmImportMode = null;
			}
		}
	}

	async function refreshAfterLibraryDataChange() {
		const tasks: Promise<unknown>[] = [
			loadCollection({ silent: true }),
			getNotifications()
				.then((next) => {
					if (!disposed) notifications = normalizeNotificationState(next);
				})
				.catch(() => undefined),
			getSnapshot()
				.then((next) => {
					if (!disposed) snapshot = next;
				})
				.catch(() => undefined),
			getHistory()
				.then((next) => {
					if (!disposed) {
						history = sortHistoryNewestFirst(
							Array.isArray(next) ? next : historyFromSnapshot(snapshot?.history)
						);
					}
				})
				.catch(() => undefined),
			refreshTrackInsights(),
			refreshPowerStatus()
		];
		if (collectionServerSupported !== false) {
			const page = collectionPageLoaded
				? refreshCollectionQuery({ silent: true })
				: Promise.resolve();
			tasks.push(page);
			tasks.push(loadCollectionFilterOptions());
		}
		await Promise.allSettled(tasks);
	}

	// -----------------------------------------------------------------------
	// Runtime actions
	// -----------------------------------------------------------------------

	async function startPartyAction() {
		if (runtimeBusy) return;
		runtimeBusy = 'start';
		try {
			runtime = await startParty();
			toasts.success('Party started');
		} catch (err) {
			toasts.error("Couldn't start the party", err);
		} finally {
			runtimeBusy = null;
		}
	}

	async function newRoomAction() {
		if (runtimeBusy) return;
		runtimeBusy = 'new-room';
		try {
			snapshot = await startNewRoom();
			toasts.success(t('settings.runtime.newRoomToast'), t('settings.runtime.newRoomDetail'));
			void refreshTrackInsights();
			void refreshPlaybackState();
		} catch (err) {
			toasts.error(t('settings.runtime.newRoomError'), errorMessage(err));
		} finally {
			runtimeBusy = null;
		}
	}

	async function stopPartyAction() {
		if (runtimeBusy) return;
		runtimeBusy = 'stop';
		try {
			runtime = await stopParty();
			toasts.info('Party stopped');
		} catch (err) {
			toasts.error("Couldn't stop the party", err);
		} finally {
			runtimeBusy = null;
		}
	}

	async function restartPartyAction() {
		if (runtimeBusy) return;
		runtimeBusy = 'restart';
		try {
			await stopParty();
			runtime = await startParty();
			toasts.success('Party restarted');
		} catch (err) {
			toasts.error("Couldn't restart the party", err);
			try {
				runtime = await getRuntimeStatus();
			} catch {
				// Keep the previous runtime view; the next event will refresh it.
			}
		} finally {
			runtimeBusy = null;
		}
	}

	async function openKiosk() {
		try {
			await openKioskWindow();
		} catch (err) {
			toasts.error("Couldn't open the party screen", err);
		}
	}

	async function confirmRuntimeActionNow() {
		const action = confirmRuntimeAction;
		if (!action || runtimeBusy) return;
		confirmRuntimeAction = null;
		if (action === 'stop') await stopPartyAction();
		else if (action === 'restart') await restartPartyAction();
		else await newRoomAction();
	}

	// -----------------------------------------------------------------------
	// Notifications
	// -----------------------------------------------------------------------

	function normalizeNotificationState(
		next: NotificationState | null | undefined
	): NotificationState {
		if (!next || !Array.isArray(next.items)) return { items: [], unread_count: 0 };
		const items = next.items
			.filter((item): item is NotificationEntry => Boolean(item && typeof item.id === 'string'))
			.map((item) => ({
				...item,
				kind: typeof item.kind === 'string' ? item.kind : '',
				group_key: typeof item.group_key === 'string' ? item.group_key : '',
				title: typeof item.title === 'string' && item.title.trim() ? item.title : 'Notification',
				detail: typeof item.detail === 'string' ? item.detail : '',
				category:
					item.category === 'guest_presence' ||
					item.category === 'skip_votes' ||
					item.category === 'likes' ||
					item.category === 'queue'
						? item.category
						: ('guest_presence' as const),
				tone: item.tone === 'success' || item.tone === 'warning' ? item.tone : ('info' as const),
				timestamp_secs:
					typeof item.timestamp_secs === 'number' && Number.isFinite(item.timestamp_secs)
						? item.timestamp_secs
						: 0,
				read: Boolean(item.read),
				count: typeof item.count === 'number' && item.count > 1 ? Math.floor(item.count) : 1,
				muted: Boolean(item.muted),
				event_id:
					typeof item.event_id === 'number' && Number.isFinite(item.event_id) ? item.event_id : 0
			}));
		return {
			items,
			unread_count:
				typeof next.unread_count === 'number' && Number.isFinite(next.unread_count)
					? Math.max(0, next.unread_count)
					: items.filter((item) => !item.read).length
		};
	}

	function loadNotificationCenter() {
		if (NotificationCenterLazy) return;
		notificationCenterLoadFailed = false;
		void import('../lib/components/NotificationCenter.svelte')
			.then((module) => {
				NotificationCenterLazy = module.default;
			})
			.catch(() => {
				notificationCenterLoadFailed = true;
			});
	}

	function openNotificationCenter() {
		if (notificationCenterOpen) return;
		loadNotificationCenter();
		notificationReturnFocus =
			document.activeElement instanceof HTMLElement ? document.activeElement : notificationBellEl;
		notificationCenterOpen = true;
	}

	function closeNotificationCenter() {
		if (!notificationCenterOpen) return;
		notificationCenterOpen = false;
		const target = notificationReturnFocus ?? notificationBellEl;
		notificationReturnFocus = null;
		if (target && target.isConnected) {
			void tick().then(() => {
				if (!notificationCenterOpen && target.isConnected) target.focus();
			});
		}
	}

	async function markNotificationReadAction(id: string) {
		if (notificationActionBusy) return;
		const target = notifications.items.find((item) => item.id === id);
		if (!target || target.read) return;
		notificationActionBusy = `read:${id}`;
		try {
			const next = await markNotificationRead(id);
			if (disposed) return;
			if (next && Array.isArray(next.items)) {
				notifications = normalizeNotificationState(next);
			} else {
				const items = notifications.items.map((item) =>
					item.id === id ? { ...item, read: true } : item
				);
				notifications = {
					items,
					unread_count: items.filter((item) => !item.read).length
				};
			}
		} catch (err) {
			if (!disposed) toasts.error("Couldn't mark notification as read", err);
		} finally {
			if (!disposed && notificationActionBusy === `read:${id}`) notificationActionBusy = null;
		}
	}

	async function markAllNotificationsReadAction() {
		if (notificationActionBusy || notifications.unread_count === 0) return;
		notificationActionBusy = 'all';
		try {
			const next = await markAllNotificationsRead();
			if (disposed) return;
			if (next && Array.isArray(next.items)) {
				notifications = normalizeNotificationState(next);
			} else {
				notifications = {
					items: notifications.items.map((item) => ({ ...item, read: true })),
					unread_count: 0
				};
			}
		} catch (err) {
			if (!disposed) toasts.error("Couldn't mark notifications as read", err);
		} finally {
			if (!disposed && notificationActionBusy === 'all') notificationActionBusy = null;
		}
	}

	async function clearNotificationsAction() {
		if (notificationActionBusy || notifications.items.length === 0) return;
		notificationActionBusy = 'clear';
		try {
			const next = await clearNotifications();
			if (disposed) return;
			if (next && Array.isArray(next.items)) {
				notifications = normalizeNotificationState(next);
			} else {
				notifications = { items: [], unread_count: 0 };
			}
			toasts.info('Notifications cleared');
		} catch (err) {
			if (!disposed) toasts.error("Couldn't clear notifications", err);
		} finally {
			if (!disposed && notificationActionBusy === 'clear') notificationActionBusy = null;
		}
	}

	// -----------------------------------------------------------------------
	// Host access controls (invite rotation/revocation, preferred port)
	// -----------------------------------------------------------------------

	function replaceUrlFragment(url: string | undefined, inviteUrl: string): string | undefined {
		if (!url) return url;
		const inviteHashIndex = inviteUrl.indexOf('#');
		if (inviteHashIndex < 0) return url;
		const urlHashIndex = url.indexOf('#');
		const base = urlHashIndex >= 0 ? url.slice(0, urlHashIndex) : url;
		return `${base}${inviteUrl.slice(inviteHashIndex)}`;
	}

	function applyGuestInviteView(invite: GuestInviteView | null | undefined) {
		if (!invite || !runtime) return;
		const info = runtime.info
			? {
					...runtime.info,
					invite_url: invite.lan_invite_url || runtime.info.invite_url,
					qr_svg: invite.lan_qr_svg || runtime.info.qr_svg,
					screen_url:
						replaceUrlFragment(runtime.info.screen_url, invite.lan_invite_url) ??
						runtime.info.screen_url
				}
			: runtime.info;
		runtime = {
			...runtime,
			info,
			public_invite_url:
				invite.public_invite_url !== undefined
					? invite.public_invite_url
					: (runtime.public_invite_url ?? null),
			public_qr_svg:
				invite.public_qr_svg !== undefined ? invite.public_qr_svg : (runtime.public_qr_svg ?? null)
		};
	}

	async function rotateInviteTokenAction() {
		if (hostActionBusy) return;
		hostActionBusy = 'rotate';
		try {
			const invite = await rotateInviteToken();
			if (disposed) return;
			applyGuestInviteView(invite);
			try {
				const next = await getRuntimeStatus();
				if (!disposed) runtime = next;
			} catch {
				// Keep the local invite update if the runtime refresh fails.
			}
			if (!disposed) {
				toasts.success(
					'Invite link rotated',
					'Old invite links and QR codes no longer work. Share the new QR code or link with guests.'
				);
			}
		} catch (err) {
			if (!disposed) toasts.error("Couldn't rotate the invite link", err);
		} finally {
			if (!disposed) hostActionBusy = null;
		}
	}

	async function revokeGuestSessionsAction() {
		if (hostActionBusy) return;
		hostActionBusy = 'revoke';
		try {
			const returned = await revokeGuestSessions();
			if (disposed) return;
			if (
				returned &&
				typeof returned === 'object' &&
				'active' in returned &&
				'guest_running' in returned
			) {
				runtime = returned;
			}
			try {
				const [rt, snap] = await Promise.all([getRuntimeStatus(), getSnapshot().catch(() => null)]);
				if (!disposed) {
					runtime = rt;
					if (snap) snapshot = snap;
				}
			} catch {
				// Keep the previous runtime and snapshot; events will refresh them.
			}
			if (!disposed) {
				toasts.success(
					'Guest sessions revoked',
					'All guests were signed out and must scan the invite again to reconnect.'
				);
			}
		} catch (err) {
			if (!disposed) toasts.error("Couldn't revoke guest sessions", err);
		} finally {
			if (!disposed) hostActionBusy = null;
		}
	}

	async function resetPreferredPortAction() {
		if (hostActionBusy) return;
		hostActionBusy = 'reset-port';
		try {
			const returned = await resetPreferredPort();
			if (disposed) return;
			if (
				returned &&
				typeof returned === 'object' &&
				'active' in returned &&
				'guest_running' in returned
			) {
				runtime = returned;
			}
			try {
				const rt = await getRuntimeStatus();
				if (!disposed) runtime = rt;
			} catch {
				// Keep the returned or previous runtime state.
			}
			if (!disposed) {
				toasts.info(
					'Preferred port reset',
					'Restart the party to bind a fresh preferred port. Guests may need the new link or QR code after restarting.'
				);
			}
		} catch (err) {
			if (!disposed) toasts.error("Couldn't reset the preferred port", err);
		} finally {
			if (!disposed) hostActionBusy = null;
		}
	}

	async function confirmHostAccessActionNow() {
		const action = confirmHostAccessAction;
		if (!action || hostActionBusy) return;
		if (action === 'rotate') await rotateInviteTokenAction();
		else await revokeGuestSessionsAction();
		if (!disposed) confirmHostAccessAction = null;
	}

	// -----------------------------------------------------------------------
	// Room actions
	// -----------------------------------------------------------------------

	async function runSnapshotAction(friendlyTitle: string, action: () => Promise<PartySnapshot>) {
		if (actionBusy) return;
		actionBusy = true;
		try {
			snapshot = await action();
		} catch (err) {
			toasts.error(friendlyTitle, err);
		} finally {
			actionBusy = false;
		}
	}

	function approveGuest(participant: string) {
		void runSnapshotAction("Couldn't approve that guest", () => approveJoin(participant));
	}

	function rejectGuest(participant: string) {
		void runSnapshotAction("Couldn't decline that request", () => rejectJoin(participant));
	}

	function changePolicy(policy: JoinPolicy) {
		void runSnapshotAction("Couldn't update who can join", () => setJoinPolicy(policy));
	}

	async function confirmKickAction() {
		if (!confirmKick || kickBusy) return;
		const member = confirmKick;
		kickBusy = true;
		try {
			snapshot = await kickParticipant(member.participant);
		} catch (err) {
			toasts.error("Couldn't remove that guest", err);
		} finally {
			kickBusy = false;
			confirmKick = null;
		}
	}

	// -----------------------------------------------------------------------
	// Navigation + unique search
	// -----------------------------------------------------------------------

	function dismissKeyboard() {
		const active = document.activeElement;
		if (active instanceof HTMLElement && active !== document.body) {
			const tag = active.tagName;
			if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || active.isContentEditable) {
				active.blur();
			}
		}
		searchInputEl?.blur();
	}

	function loadSupportPage() {
		if (SupportPageLazy) return;
		supportPageLoadFailed = false;
		void import('../lib/components/SupportPage.svelte')
			.then((module) => {
				SupportPageLazy = module.default;
			})
			.catch(() => {
				supportPageLoadFailed = true;
			});
	}

	function loadContributorsPage() {
		if (ContributorsPageLazy) return;
		contributorsPageLoadFailed = false;
		void import('../lib/components/ContributorsPage.svelte')
			.then((module) => {
				ContributorsPageLazy = module.default;
			})
			.catch(() => {
				contributorsPageLoadFailed = true;
			});
	}

	function prefetchWorkspace(next: Workspace) {
		if (next === 'support') loadSupportPage();
		else if (next === 'contributors') loadContributorsPage();
	}

	function selectWorkspace(next: Workspace) {
		dismissKeyboard();
		searchFocused = false;
		prefetchWorkspace(next);
		if (collectionFoldersOpen) {
			collectionFoldersOpen = false;
			collectionPathOpen = false;
		}
		if (next !== 'search') closeSuggestions({ restorePreview: true });
		if (workspace === next) {
			mobileQueueOpen = false;
			return;
		}
		if (confirmKick && !kickBusy) confirmKick = null;
		if (confirmModerateSkip && !moderateBusy) confirmModerateSkip = false;
		mobileQueueOpen = false;
		volumeMenuOpen = false;
		if (
			(next === 'support' || next === 'contributors') &&
			workspace !== 'support' &&
			workspace !== 'contributors'
		) {
			supportReturnWorkspace = workspace;
		}
		workspace = next;
		if (next === 'sounds') {
			flushPendingCollectionMetadataTracks();
			if (!collection && !collectionLoading) void loadCollection();
			if (collectionServerSupported !== false) {
				void refreshCollectionQuery({ silent: collectionPageLoaded });
				void loadCollectionFilterOptions();
			}
		} else {
			if (collectionMetadataFlushTimer) {
				clearTimeout(collectionMetadataFlushTimer);
				collectionMetadataFlushTimer = undefined;
			}
			pendingCollectionMetadataTracks = new Map();
		}
		if (next === 'settings') {
			void refreshPowerStatus();
			if (!storageStats && !storageLoading && storageSupported !== false) {
				void loadStorageStats();
			}
		}
		void tick().then(() => mainEl?.scrollTo({ top: 0 }));
	}

	function openRuntimeSettings() {
		selectWorkspace('settings');
		runtimeOpen = true;
		void tick().then(() => {
			runtimePanelEl?.scrollIntoView({ block: 'start', behavior: 'smooth' });
		});
	}

	function openSupportWorkspace() {
		supportPromptDismissedSession = true;
		selectWorkspace('support');
	}

	function openContributorsWorkspace() {
		selectWorkspace('contributors');
	}

	function returnFromFundingWorkspace() {
		selectWorkspace(supportReturnWorkspace);
	}

	async function refreshSupportPromptState(options: { force?: boolean } = {}) {
		if (disposed || !booted || bootError) return;
		if (supportRefreshInFlight) return;
		const now = Date.now();
		if (!options.force && now - supportRefreshLastAt < 15_000) return;
		supportRefreshInFlight = true;
		supportRefreshLastAt = now;
		try {
			const next = await getSupportPromptState();
			if (!disposed && next) {
				supportPromptState = next;
				supportPromptLoaded = true;
			}
		} catch {
			// Support reminders are optional; older backend builds may omit these commands.
		} finally {
			supportRefreshInFlight = false;
		}
	}

	function scheduleSupportPromptRefresh(delay = 600) {
		if (disposed) return;
		if (supportRefreshTimer) clearTimeout(supportRefreshTimer);
		supportRefreshTimer = setTimeout(() => {
			supportRefreshTimer = undefined;
			if (!disposed) void refreshSupportPromptState({ force: true });
		}, delay);
	}

	function dismissSupportPromptForSession() {
		supportPromptDismissedSession = true;
	}

	function syncSupportSettingsState(next: SupportPromptState) {
		if (!appSettings) return;
		const existing = appSettings.support_prompts;
		appSettings = {
			...appSettings,
			support_prompts: {
				opt_out: next.opt_out,
				snoozed_until_unix: next.snoozed_until_unix,
				next_eligible_unix: next.next_eligible_unix,
				recent_impressions_unix: existing?.recent_impressions_unix ?? [],
				first_seen_unix: existing?.first_seen_unix ?? null
			}
		};
	}

	async function snoozeSupportPromptAction() {
		if (supportPromptBusy) return;
		supportPromptBusy = true;
		supportPromptDismissedSession = true;
		try {
			const next = await snoozeSupportPrompt();
			if (!disposed && next) {
				supportPromptState = next;
				supportPromptLoaded = true;
				syncSupportSettingsState(next);
			}
		} catch {
			// Failures stay silent; the reminder is dismissed for this session.
		} finally {
			if (!disposed) supportPromptBusy = false;
		}
	}

	async function optOutSupportPromptAction() {
		if (supportPromptBusy) return;
		supportPromptBusy = true;
		supportPromptDismissedSession = true;
		try {
			const next = await setSupportPromptOptOut(true);
			if (!disposed && next) {
				supportPromptState = next;
				supportPromptLoaded = true;
				syncSupportSettingsState(next);
			}
		} catch {
			// Failures stay silent; the reminder is dismissed for this session.
		} finally {
			if (!disposed) supportPromptBusy = false;
		}
	}

	async function updateSupportOptOut(nextOptOut: boolean) {
		if (supportOptOutBusy) return;
		supportOptOutBusy = true;
		supportOptOutError = null;
		supportPromptDismissedSession = true;
		try {
			const next = await setSupportPromptOptOut(nextOptOut);
			if (disposed) return;
			if (next) {
				supportPromptState = next;
				supportPromptLoaded = true;
				syncSupportSettingsState(next);
			} else {
				supportOptOutError = t('settings.support.updateFailed');
			}
		} catch {
			if (!disposed) supportOptOutError = t('settings.support.updateFailed');
		} finally {
			if (!disposed) supportOptOutBusy = false;
		}
	}

	function focusSearch() {
		mobileQueueOpen = false;
		restoreSearchPreview();
		if (!isDesktop && workspace !== 'search') {
			workspace = 'search';
			void tick().then(() => mainEl?.scrollTo({ top: 0 }));
		}
		void tick().then(() => {
			searchInputEl?.focus();
			searchInputEl?.select();
			if (combinedSuggestions.length > 0) suggestionsOpen = true;
		});
	}

	function openMobileQueue() {
		dismissKeyboard();
		mobileQueueOpen = true;
		void tick().then(() => mobileQueueCloseEl?.focus());
	}

	function clearLyricsManualScrollTimer() {
		if (lyricsManualScrollTimer) {
			clearTimeout(lyricsManualScrollTimer);
			lyricsManualScrollTimer = undefined;
		}
	}

	function resumeLyricsAutoFollow() {
		clearLyricsManualScrollTimer();
		lyricsAutoFollow = true;
	}

	function pauseLyricsAutoFollow() {
		if (!expandedOpen || !lyricsExpanded) return;
		lyricsAutoFollow = false;
		clearLyricsManualScrollTimer();
		lyricsManualScrollTimer = setTimeout(() => {
			lyricsManualScrollTimer = undefined;
			if (!disposed) lyricsAutoFollow = true;
		}, LYRICS_AUTO_FOLLOW_RESUME_MS);
	}

	function handleLyricsPointerDown(event: PointerEvent) {
		const target = event.target;
		if (target instanceof Element && target.closest('[data-lyric-seek]')) return;
		pauseLyricsAutoFollow();
	}

	function handleLyricsTouchStart(event: TouchEvent) {
		const target = event.target;
		if (target instanceof Element && target.closest('[data-lyric-seek]')) return;
		pauseLyricsAutoFollow();
	}

	function preventLyricSelection(event: Event) {
		event.preventDefault();
	}

	function clearLyricsSelection() {
		if (typeof window === 'undefined') return;
		const selection = window.getSelection();
		if (selection && !selection.isCollapsed) selection.removeAllRanges();
	}

	function seekToLyricLine(timeSecs: number | null | undefined) {
		if (timeSecs == null || !Number.isFinite(timeSecs)) return;
		if (!current || !playbackSeekAvailable) {
			if (current) notifySeekUnavailable();
			return;
		}
		clearLyricsSelection();
		resumeLyricsAutoFollow();
		void seekTo(timeSecs);
	}

	async function ensureLyrics(force = false) {
		const track = current;
		if (!track) return;
		const key = `${track.playback_id}:${track.provider}:${track.source_id}`;
		if (!force && lyricsTrackKey === key && (lyrics !== null || lyricsLoading)) return;
		if (lyricsTrackKey !== key) {
			lyricsTrackKey = key;
			lyrics = null;
		}
		const seq = ++lyricsSeq;
		lyricsLoading = true;
		lyricsError = null;
		if (force) lyrics = null;
		try {
			const result = await getLyrics(
				track.provider,
				track.source_id,
				track.title,
				durationSecs ?? null,
				null
			);
			if (disposed || seq !== lyricsSeq || lyricsTrackKey !== key) return;
			lyrics = result;
		} catch (err) {
			if (disposed || seq !== lyricsSeq || lyricsTrackKey !== key) return;
			lyrics = null;
			lyricsError = errorMessage(err);
		} finally {
			if (!disposed && seq === lyricsSeq) lyricsLoading = false;
		}
	}

	function pushExpandedHistorySentinel() {
		if (typeof window === 'undefined' || expandedHistoryPushed) return;
		try {
			const browserHistory = window.history;
			const currentState =
				browserHistory.state && typeof browserHistory.state === 'object'
					? (browserHistory.state as Record<string, unknown>)
					: {};
			browserHistory.pushState(
				{ ...currentState, [NOW_PLAYING_HISTORY_KEY]: 'now-playing' },
				'',
				window.location.href
			);
			expandedHistoryPushed = true;
		} catch {
			expandedHistoryPushed = false;
		}
	}

	function consumeExpandedHistorySentinel() {
		if (!expandedHistoryPushed) return;
		expandedHistoryPushed = false;
		if (typeof window === 'undefined') return;
		const state = window.history.state as Record<string, unknown> | null;
		if (state && state[NOW_PLAYING_HISTORY_KEY] === 'now-playing') {
			pendingHistoryBack = true;
			try {
				window.history.back();
			} catch {
				pendingHistoryBack = false;
			}
		}
	}

	function handlePopState() {
		if (pendingHistoryBack) {
			pendingHistoryBack = false;
			return;
		}
		if (!expandedOpen || !expandedHistoryPushed) return;
		const state =
			typeof window !== 'undefined'
				? (window.history.state as Record<string, unknown> | null)
				: null;
		if (state && state[NOW_PLAYING_HISTORY_KEY] === 'now-playing') return;
		expandedHistoryPushed = false;
		closeExpandedNowPlaying({ fromHistory: true });
	}

	function openExpandedNowPlaying() {
		if (!current || expandedOpen) return;
		mobileQueueOpen = false;
		expandedReturnFocus =
			document.activeElement instanceof HTMLElement ? document.activeElement : null;
		dismissKeyboard();
		resumeLyricsAutoFollow();
		expandedOpen = true;
		pushExpandedHistorySentinel();
		if (lyricsExpanded) void ensureLyrics();
	}

	function toggleLyricsExpanded() {
		lyricsExpanded = !lyricsExpanded;
		if (lyricsExpanded) {
			resumeLyricsAutoFollow();
			if (current) void ensureLyrics();
		} else {
			clearLyricsManualScrollTimer();
		}
	}

	function openExpandedLyrics() {
		if (!current) return;
		lyricsExpanded = true;
		resumeLyricsAutoFollow();
		if (!expandedOpen) openExpandedNowPlaying();
		void ensureLyrics();
		void tick().then(() => {
			lyricsPanelEl?.scrollIntoView({ block: 'start', behavior: 'smooth' });
		});
	}

	function closeExpandedNowPlaying(
		options: { fromHistory?: boolean; restoreFocus?: boolean } = {}
	) {
		if (!expandedOpen) return;
		resumeLyricsAutoFollow();
		expandedOpen = false;
		if (!options.fromHistory) consumeExpandedHistorySentinel();
		const target = options.restoreFocus === false ? null : expandedReturnFocus;
		expandedReturnFocus = null;
		if (target) {
			void tick().then(() => {
				if (target.isConnected) target.focus();
			});
		}
	}

	function trapDialogFocus(event: KeyboardEvent, container: HTMLElement | null) {
		if (!container) return;
		const focusables = Array.from(
			container.querySelectorAll<HTMLElement>(
				'button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), a[href], summary, [tabindex]:not([tabindex="-1"])'
			)
		).filter(
			(element) =>
				!element.hasAttribute('hidden') &&
				element.getClientRects().length > 0 &&
				!element.closest('[hidden]')
		);
		if (focusables.length === 0) {
			event.preventDefault();
			return;
		}
		const first = focusables[0];
		const last = focusables[focusables.length - 1];
		const active = document.activeElement;
		if (event.shiftKey) {
			if (active === first || !container.contains(active)) {
				event.preventDefault();
				last.focus();
			}
		} else if (active === last) {
			event.preventDefault();
			first.focus();
		}
	}

	function trapExpandedFocus(event: KeyboardEvent) {
		trapDialogFocus(event, expandedDialogEl);
	}

	function handleGlobalKeydown(event: KeyboardEvent) {
		// The notification center owns its own Escape/Tab handling while mounted.
		if (notificationCenterOpen) {
			if (!NotificationCenterLazy && event.key === 'Escape') {
				event.preventDefault();
				closeNotificationCenter();
			}
			return;
		}
		if (transitionSheetOpen) {
			if (event.key === 'Escape') {
				event.preventDefault();
				closeTransitionSheet();
			}
			return;
		}
		if (confirmRuntimeAction) {
			if (event.key === 'Escape' && !runtimeBusy) {
				event.preventDefault();
				confirmRuntimeAction = null;
			}
			return;
		}
		if (confirmHostAccessAction) {
			if (event.key === 'Escape' && !hostActionBusy) {
				event.preventDefault();
				confirmHostAccessAction = null;
			}
			return;
		}
		if (confirmKick) {
			if (event.key === 'Escape' && !kickBusy) {
				event.preventDefault();
				confirmKick = null;
			}
			return;
		}
		if (confirmModerateSkip) {
			if (event.key === 'Escape' && !moderateBusy) {
				event.preventDefault();
				confirmModerateSkip = false;
			}
			return;
		}
		if (confirmRemoveFolder) {
			if (event.key === 'Escape' && !removeFolderBusy) {
				event.preventDefault();
				confirmRemoveFolder = null;
			}
			return;
		}
		if (confirmClearScope) {
			if (event.key === 'Escape' && storageClearBusy === null) {
				event.preventDefault();
				confirmClearScope = null;
			}
			return;
		}
		if (confirmImportMode) {
			if (event.key === 'Escape' && !storageImportBusy) {
				event.preventDefault();
				confirmImportMode = null;
			}
			return;
		}
		if (collectionFoldersOpen) {
			if (event.key === 'Escape') {
				event.preventDefault();
				closeCollectionFoldersDialog();
			} else if (event.key === 'Tab') {
				trapDialogFocus(event, collectionFoldersDialogEl);
			}
			return;
		}
		if (expandedOpen) {
			if (event.key === 'Escape') {
				event.preventDefault();
				closeExpandedNowPlaying();
			} else if (event.key === 'Tab') {
				trapExpandedFocus(event);
			}
			return;
		}
		if (mobileQueueOpen) {
			if (event.key === 'Escape') {
				event.preventDefault();
				mobileQueueOpen = false;
			}
			return;
		}
		if (event.defaultPrevented) return;
		const key = event.key.toLowerCase();
		if ((event.ctrlKey || event.metaKey) && key === 'k') {
			event.preventDefault();
			focusSearch();
			return;
		}
		if (event.key === 'Escape') {
			closeSuggestions({ restorePreview: true });
			searchFocused = false;
			volumeMenuOpen = false;
			return;
		}
		const target = event.target as HTMLElement | null;
		const tag = target?.tagName?.toLowerCase();
		const editable =
			tag === 'input' ||
			tag === 'textarea' ||
			tag === 'select' ||
			Boolean(target?.isContentEditable);
		if (editable || event.ctrlKey || event.metaKey || event.altKey || event.repeat) return;
		if (isDesktop && event.key.length === 1 && /[\p{L}\p{N}]/u.test(event.key)) {
			event.preventDefault();
			focusSearchForTyping(event.key);
			return;
		}
		if (event.key === '/') {
			event.preventDefault();
			focusSearch();
			return;
		}
		if (event.code === 'Space' && tag !== 'button' && tag !== 'a' && tag !== 'summary') {
			if (!current || audioBusy) return;
			event.preventDefault();
			void togglePlayback();
			return;
		}
		if (key === 'l') {
			if (!current) return;
			event.preventDefault();
			openExpandedLyrics();
			return;
		}
		if (key === 's') {
			if (!current || skipBusy) return;
			event.preventDefault();
			void skipAction();
			return;
		}
		if (key === 'm') {
			event.preventDefault();
			toggleMute();
		}
	}

	function resetSearchPreview() {
		searchPreviewBase = null;
	}

	function restoreSearchPreview() {
		if (searchPreviewBase !== null) {
			query = searchPreviewBase;
			searchPreviewBase = null;
		}
	}

	function searchLookupTerm(): string {
		return (searchPreviewBase ?? query).trim();
	}

	function closeSuggestions(options: { restorePreview?: boolean } = {}) {
		if (options.restorePreview) restoreSearchPreview();
		else resetSearchPreview();
		if (suggestTimer) {
			clearTimeout(suggestTimer);
			suggestTimer = undefined;
		}
		suggestSeq += 1;
		suggestions = [];
		activeSuggestion = -1;
		suggestionsOpen = false;
	}

	function normalizeSearchCursor(value: unknown): string | null {
		return typeof value === 'string' && value.length > 0 ? value : null;
	}

	function isSearchNearBottom(): boolean {
		if (workspace !== 'search') return false;
		const node = mainEl;
		if (!node) return false;
		if (node.scrollHeight - node.scrollTop - node.clientHeight <= LOAD_MORE_SCROLL_THRESHOLD) {
			return true;
		}
		const sentinel = searchSentinelEl;
		if (!sentinel) return false;
		const rootRect = node.getBoundingClientRect();
		const sentinelRect = sentinel.getBoundingClientRect();
		return (
			sentinelRect.top <= rootRect.bottom + LOAD_MORE_SCROLL_THRESHOLD &&
			sentinelRect.bottom >= rootRect.top - LOAD_MORE_SCROLL_THRESHOLD
		);
	}

	function scheduleSearchAutoFill() {
		if (disposed || searchAutoFillQueued) return;
		searchAutoFillQueued = true;
		void tick().then(() => {
			searchAutoFillQueued = false;
			if (disposed || workspace !== 'search') return;
			if (!hasMoreResults || loadingMore || searching || loadMoreError || searchLoadMorePaused) {
				return;
			}
			if (isSearchNearBottom()) void loadMore({ auto: true });
		});
	}

	function mergeSearchResults(
		existing: MusicSearchResult[],
		incoming: MusicSearchResult[]
	): { items: MusicSearchResult[]; added: number } {
		return mergeSearchResultPages(existing, incoming);
	}

	function searchErrorText(error: unknown): string {
		const code = structuredErrorCode(error);
		if (code === 'cursor_expired') return t('search.cursorExpired');
		if (code === 'invalid_artist') return t('search.invalidArtist');
		return errorMessage(error);
	}

	function resultsLiveMessage(count: number): string {
		return count === 1 ? t('search.resultsLoadedOne') : t('search.resultsLoaded', { count });
	}

	function albumBodyId(key: string): string {
		let hash = 0;
		for (let index = 0; index < key.length; index += 1) {
			hash = (hash * 31 + key.charCodeAt(index)) | 0;
		}
		return `search-album-body-${Math.abs(hash)}`;
	}

	function toggleAlbumRow(key: string) {
		const next = new Set(collapsedAlbumKeys);
		if (next.has(key)) next.delete(key);
		else next.add(key);
		collapsedAlbumKeys = next;
	}

	function selectResultSource(
		item: MusicSearchResult,
		source: { provider: string; source_id: string }
	) {
		selectedSourceKeys = {
			...selectedSourceKeys,
			[resultIdentity(item)]: trackKey(source.provider, source.source_id)
		};
	}

	// --- Lazy quality resolution -------------------------------------------------

	function qualityForResult(item: MusicSearchResult): QualityInfo | null {
		return bestQualityForResult(item, qualityCache);
	}

	function qualityRowStatus(item: MusicSearchResult): QualityUiStatus | null {
		const keys = new Set<string>([resultKey(item)]);
		for (const source of resultSources(item)) {
			keys.add(trackKey(source.provider, source.source_id));
		}
		for (const key of keys) {
			const state = qualityStates[key];
			if (state === 'loading') return 'loading';
		}
		return null;
	}

	function sourceNeedsQualityResolution(source: {
		provider: string;
		source_id: string;
		cached?: boolean;
		origin?: string | null;
		quality?: QualityInfo | null;
	}): boolean {
		if (!QUALITY_PROVIDERS.has(source.provider)) return false;
		if (source.quality && qualityLabelDescriptorFor(source.quality)) return false;
		const key = trackKey(source.provider, source.source_id);
		if (
			qualityCache[key] ||
			qualityStates[key] ||
			qualityInFlightKeys.has(key) ||
			qualityQueuedKeys.has(key)
		) {
			return false;
		}
		return true;
	}

	// Local wrapper keeps quality import out of the hot path while validating hints.
	function qualityLabelDescriptorFor(quality: QualityInfo | null | undefined): boolean {
		if (!quality) return false;
		const tier = quality.tier ?? 'unknown';
		if (tier !== 'unknown') return true;
		return Boolean(
			(quality.codec && quality.codec.trim()) ||
			(quality.container && quality.container.trim()) ||
			(typeof quality.bitrate_kbps === 'number' && quality.bitrate_kbps > 0) ||
			(quality.protocol && quality.protocol.trim())
		);
	}

	function shouldResolveQuality(item: MusicSearchResult): boolean {
		if (qualityForResult(item)) return false;
		return resultSources(item).some((source) => sourceNeedsQualityResolution(source));
	}

	function ensureQualityObserver(): IntersectionObserver | null {
		if (typeof IntersectionObserver !== 'function') return null;
		if (!qualityObserver) {
			qualityObserver = new IntersectionObserver(
				(entries) => {
					for (const entry of entries) {
						if (!entry.isIntersecting) continue;
						const item = qualityNodeItems.get(entry.target);
						qualityObserver?.unobserve(entry.target);
						if (item) enqueueResultQuality(item);
					}
				},
				{
					root: mainEl,
					rootMargin: '120px 0px',
					threshold: 0.01
				}
			);
		}
		return qualityObserver;
	}

	function observeSearchQuality(node: HTMLElement, item: MusicSearchResult) {
		const configure = (next: MusicSearchResult) => {
			qualityNodeItems.set(node, next);
			if (shouldResolveQuality(next)) {
				const observer = ensureQualityObserver();
				if (observer) observer.observe(node);
			} else {
				qualityObserver?.unobserve(node);
			}
		};
		configure(item);
		return {
			update(next: MusicSearchResult) {
				configure(next);
			},
			destroy() {
				qualityObserver?.unobserve(node);
				qualityNodeItems.delete(node);
			}
		};
	}

	function enqueueResultQuality(item: MusicSearchResult) {
		if (disposed || qualityForResult(item)) return;
		let changed = false;
		const nextStates = { ...qualityStates };
		for (const source of resultSources(item)) {
			if (!sourceNeedsQualityResolution(source)) continue;
			const key = trackKey(source.provider, source.source_id);
			if (qualityQueuedKeys.has(key) || qualityInFlightKeys.has(key) || qualityStates[key]) {
				continue;
			}
			qualityQueuedKeys.add(key);
			qualityQueue.push({ provider: source.provider, source_id: source.source_id });
			nextStates[key] = 'loading';
			changed = true;
		}
		if (changed) {
			qualityStates = nextStates;
			scheduleQualityFlush();
		}
	}

	function scheduleQualityFlush() {
		if (disposed || qualityFlushTimer) return;
		qualityFlushTimer = setTimeout(() => {
			qualityFlushTimer = undefined;
			void flushQualityQueue();
		}, QUALITY_DEBOUNCE_MS);
	}

	function clearPendingQualityQueue() {
		if (qualityFlushTimer) {
			clearTimeout(qualityFlushTimer);
			qualityFlushTimer = undefined;
		}
		if (qualityQueuedKeys.size === 0) {
			qualityQueue.length = 0;
			return;
		}
		const nextStates = { ...qualityStates };
		for (const key of qualityQueuedKeys) {
			if (nextStates[key] === 'loading') delete nextStates[key];
		}
		qualityQueuedKeys.clear();
		qualityQueue.length = 0;
		qualityStates = nextStates;
	}

	function applyQualityResolutions(
		batch: QualityItemRequest[],
		resolutions: Awaited<ReturnType<typeof resolveMusicQuality>>
	) {
		const nextCache = { ...qualityCache };
		const nextStates = { ...qualityStates };
		const byKey = new Map(
			resolutions.map((entry) => [trackKey(entry.provider, entry.source_id), entry])
		);
		let resolvedCount = 0;
		for (const request of batch) {
			const key = trackKey(request.provider, request.source_id);
			const resolution = byKey.get(key);
			if (!resolution) {
				nextStates[key] = 'unavailable';
				continue;
			}
			if (resolution.status === 'resolved' && resolution.quality) {
				nextCache[key] = resolution.quality;
				nextStates[key] = 'resolved';
				resolvedCount += 1;
			} else {
				nextStates[key] = resolution.status;
			}
		}
		qualityCache = nextCache;
		qualityStates = nextStates;
		if (resolvedCount > 0) {
			qualityLiveMessage = t('quality.batchResolved', { count: resolvedCount });
		}
	}

	async function flushQualityQueue() {
		if (qualityFlushing) return;
		qualityFlushing = true;
		try {
			while (!disposed && qualityQueue.length > 0) {
				const batch: QualityItemRequest[] = [];
				while (batch.length < QUALITY_BATCH_SIZE && qualityQueue.length > 0) {
					const next = qualityQueue.shift();
					if (!next) break;
					const key = trackKey(next.provider, next.source_id);
					qualityQueuedKeys.delete(key);
					if (
						qualityInFlightKeys.has(key) ||
						qualityCache[key] ||
						qualityStates[key] === 'resolved' ||
						qualityStates[key] === 'unavailable' ||
						qualityStates[key] === 'unsupported'
					) {
						continue;
					}
					qualityInFlightKeys.add(key);
					batch.push(next);
				}
				if (batch.length === 0) continue;
				try {
					const resolutions = await resolveMusicQuality(batch);
					if (disposed) return;
					applyQualityResolutions(batch, resolutions);
				} catch {
					if (disposed) return;
					const nextStates = { ...qualityStates };
					for (const request of batch) {
						nextStates[trackKey(request.provider, request.source_id)] = 'unavailable';
					}
					qualityStates = nextStates;
				} finally {
					for (const request of batch) {
						qualityInFlightKeys.delete(trackKey(request.provider, request.source_id));
					}
				}
			}
		} finally {
			qualityFlushing = false;
			if (!disposed && qualityQueue.length > 0) scheduleQualityFlush();
		}
	}

	function cancelScheduledLoadMore() {
		if (loadMoreRaf != null) {
			if (typeof cancelAnimationFrame === 'function') cancelAnimationFrame(loadMoreRaf);
			loadMoreRaf = null;
		}
		if (loadMoreTimer) {
			clearTimeout(loadMoreTimer);
			loadMoreTimer = undefined;
		}
	}

	function resetSearchState() {
		searchSeq += 1;
		cancelScheduledLoadMore();
		clearPendingQualityQueue();
		loadingMore = false;
		searching = false;
		loadMoreError = null;
		searchLoadMorePaused = false;
		seenSearchCursors = new Set();
		lastLoadMoreAt = 0;
		submittedQuery = '';
		submittedArtist = null;
		artistFilter = null;
		artistFilterMeta = null;
		searchRefreshedNotice = false;
		searchLiveMessage = '';
		artistFilterLiveMessage = '';
		qualityLiveMessage = '';
		cursorRestartAttempted = false;
		results = [];
		nextCursor = null;
		searched = false;
		searchError = null;
		collapsedAlbumKeys = new Set();
		providerFilter = youtubeUnavailable ? 'soundcloud' : 'all';
		providerForcedByHealth = youtubeUnavailable;
		closeSuggestions();
	}

	function clearSearch() {
		query = '';
		resetSearchState();
		searchFocused = false;
		if (isDesktop) {
			focusSearch();
		} else {
			dismissKeyboard();
		}
	}

	function applyQueryValue(value: string) {
		resetSearchPreview();
		query = value;
		if (suggestTimer) {
			clearTimeout(suggestTimer);
			suggestTimer = undefined;
		}
		const trimmed = value.trim();
		if (!trimmed) {
			resetSearchState();
			return;
		}
		if (trimmed.length < 2 || detectMediaUrl(trimmed)) {
			suggestSeq += 1;
			suggestions = [];
			activeSuggestion = -1;
			suggestionsOpen = detectMediaUrl(trimmed) ? false : collectionSearchSuggestions.length > 0;
			return;
		}
		const seq = ++suggestSeq;
		suggestions = [];
		activeSuggestion = -1;
		suggestionsOpen = collectionSearchSuggestions.length > 0;
		suggestTimer = setTimeout(() => {
			suggestTimer = undefined;
			void loadSuggestions(trimmed, seq);
		}, 180);
	}

	function handleQueryInput(event: Event) {
		applyQueryValue((event.currentTarget as HTMLInputElement).value);
	}

	function focusSearchForTyping(character: string) {
		mobileQueueOpen = false;
		volumeMenuOpen = false;
		searchFocused = true;
		applyQueryValue(character);
		void tick().then(() => {
			const input = searchInputEl;
			if (!input) return;
			input.focus();
			const end = input.value.length;
			input.setSelectionRange(end, end);
			if (combinedSuggestions.length > 0) suggestionsOpen = true;
		});
	}

	async function loadSuggestions(value: string, seq: number) {
		try {
			const found = await searchMusicSuggestions(value);
			if (disposed || seq !== suggestSeq || searchLookupTerm() !== value) return;
			suggestions = found.slice(0, 8);
			if (searchPreviewBase === null) activeSuggestion = -1;
			suggestionsOpen = suggestions.length > 0 || collectionSearchSuggestions.length > 0;
		} catch {
			if (seq === suggestSeq && searchLookupTerm() === value) {
				suggestions = [];
				if (searchPreviewBase === null) activeSuggestion = -1;
				suggestionsOpen = collectionSearchSuggestions.length > 0;
			}
		}
	}

	function suggestionPreviewText(item: SearchSuggestionItem): string {
		if (item.kind === 'collection') return item.track.title;
		if (item.kind === 'artist') {
			return (
				item.suggestion.artist?.trim() ||
				item.suggestion.text.trim() ||
				artistSuggestionName(item.suggestion)
			);
		}
		return item.suggestion.text.trim();
	}

	function onSearchKeydown(event: KeyboardEvent) {
		if (event.key === 'Escape') {
			if (suggestionsOpen || combinedSuggestions.length > 0 || searchPreviewBase !== null) {
				event.preventDefault();
				restoreSearchPreview();
				suggestionsOpen = false;
				activeSuggestion = -1;
			}
			return;
		}
		if (combinedSuggestions.length === 0) return;
		if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
			const preview = searchSuggestionPreview({
				key: event.key,
				open: suggestionsOpen,
				activeIndex: activeSuggestion,
				currentValue: query,
				baseValue: searchPreviewBase,
				optionTexts: combinedSuggestions.map(suggestionPreviewText)
			});
			if (!preview.handled) return;
			event.preventDefault();
			searchPreviewBase = preview.baseValue;
			activeSuggestion = preview.activeIndex;
			if (preview.value !== query) query = preview.value;
			if (event.key === 'ArrowDown') suggestionsOpen = true;
			return;
		}
		if (event.key === 'Enter' && suggestionsOpen && activeSuggestion >= 0) {
			const picked = combinedSuggestions[activeSuggestion];
			if (picked) {
				event.preventDefault();
				if (picked.kind === 'collection') chooseCollectionSuggestion(picked.track);
				else if (picked.kind === 'artist') chooseArtistSuggestion(picked.suggestion);
				else chooseSuggestion(picked.suggestion);
			}
		}
	}

	const SEARCH_HISTORY_KEY = 'party-player.search-history';

	function normalizeSearchDurationMinutes(value: number): number {
		if (!Number.isFinite(value)) return DEFAULT_SEARCH_DURATION_MINUTES;
		return Math.min(MAX_SEARCH_DURATION_MINUTES, Math.max(1, Math.round(value)));
	}

	function loadSearchHistory() {
		try {
			const raw = localStorage.getItem(SEARCH_HISTORY_KEY);
			const parsed = raw ? JSON.parse(raw) : [];
			searchHistory = Array.isArray(parsed)
				? parsed
						.filter((item): item is string => typeof item === 'string' && item.trim().length > 0)
						.slice(0, 6)
				: [];
		} catch {
			searchHistory = [];
		}
	}

	function rememberSearch(term: string) {
		const clean = term.trim();
		if (!clean) return;
		searchHistory = [clean, ...searchHistory.filter((item) => item !== clean)].slice(0, 6);
		try {
			localStorage.setItem(SEARCH_HISTORY_KEY, JSON.stringify(searchHistory));
		} catch {
			// Search history is a convenience only.
		}
	}

	function rememberResultDurations(items: MusicSearchResult[]) {
		const next = { ...knownDurations };
		let changed = false;
		for (const item of items) {
			if (item.duration_secs != null && item.duration_secs > 0) {
				const key = `${item.provider}:${item.source_id}`;
				if (next[key] !== item.duration_secs) {
					next[key] = item.duration_secs;
					changed = true;
				}
			}
		}
		if (changed) knownDurations = next;
	}

	function queueState(provider: string, sourceId: string): QueueButtonState {
		return deriveQueueState(provider, sourceId, snapshot, submittingKey);
	}

	function artistSuggestionName(suggestion: SearchSuggestion): string {
		return cleanArtist(suggestion.artist ?? suggestion.text) ?? suggestion.text.trim();
	}

	function chooseSuggestion(suggestion: SearchSuggestion | string) {
		const text = typeof suggestion === 'string' ? suggestion.trim() : suggestion.text.trim();
		if (!text) return;
		query = text;
		searchFocused = false;
		dismissKeyboard();
		closeSuggestions();
		submitSearch();
	}

	function chooseArtistSuggestion(suggestion: SearchSuggestion) {
		const artist = normalizeArtistFilter(suggestion.artist ?? suggestion.text);
		if (!artist) return;
		artistFilter = artist;
		artistFilterMeta = {
			provider:
				suggestion.provider ??
				artistSuggestionProviders(suggestion)[0] ??
				(suggestion.local ? 'local' : null),
			icon_url: suggestion.icon_url ?? null
		};
		query = suggestion.artist?.trim() || suggestion.text.trim() || artist;
		searchFocused = false;
		dismissKeyboard();
		closeSuggestions();
		selectWorkspace('search');
		artistFilterLiveMessage = t('discovery.artistChipApplied', { artist });
		void runSearch(query, { artist });
	}

	function followedArtistMatchKey(name: string | null | undefined): string {
		return cleanArtist(name)?.trim().toLowerCase() ?? '';
	}

	function isArtistFollowed(name: string | null | undefined): boolean {
		const key = followedArtistMatchKey(name);
		if (!key) return false;
		return followedArtists.some((entry) => followedArtistMatchKey(entry.name) === key);
	}

	function applyFollowedArtists(next: FollowedArtist[]) {
		followedArtists = Array.isArray(next) ? next : [];
		followedArtistsLoading = false;
		followedArtistsError = null;
	}

	async function updateArtistFollow(name: string, provider: string | null, followed: boolean) {
		const artist = normalizeArtistFilter(name);
		if (!artist || followedArtistBusy) return;
		followedArtistBusy = artist.toLowerCase();
		try {
			const next = await setFollowedArtist(artist, provider, followed);
			if (disposed) return;
			applyFollowedArtists(next);
			toasts.success(
				followed
					? t('artists.followedToast', { artist })
					: t('artists.unfollowedToast', { artist }),
				followed ? t('artists.followedToastDetail') : t('artists.unfollowedToastDetail', { artist })
			);
		} catch (err) {
			if (!disposed) {
				const message = errorMessage(err);
				followedArtistsError = message;
				toasts.error(t('artists.followError'), message);
			}
		} finally {
			if (!disposed) followedArtistBusy = null;
		}
	}

	function toggleArtistFollow(name: string | null | undefined, provider: string | null = null) {
		const artist = normalizeArtistFilter(name);
		if (!artist || followedArtistBusy) return;
		void updateArtistFollow(artist, provider, !isArtistFollowed(artist));
	}

	async function refreshFollowedArtistsAction() {
		if (followedArtistsRefreshing || followedArtistsLoading) return;
		followedArtistsRefreshing = true;
		followedArtistsError = null;
		try {
			const next = await refreshFollowedArtists();
			if (disposed) return;
			applyFollowedArtists(next);
			toasts.success(
				t('artists.refreshed'),
				next.length === 1
					? t('artists.refreshedDetailOne')
					: t('artists.refreshedDetail', { count: next.length })
			);
		} catch (err) {
			if (!disposed) {
				const message = errorMessage(err);
				followedArtistsError = message;
				toasts.error(t('artists.refreshError'), message);
			}
		} finally {
			if (!disposed) followedArtistsRefreshing = false;
		}
	}

	function openArtist(raw: string | null | undefined) {
		const artist = normalizeArtistFilter(raw);
		if (!artist) return;
		if (expandedOpen) closeExpandedNowPlaying({ restoreFocus: false });
		mobileQueueOpen = false;
		dismissKeyboard();
		closeSuggestions();
		if (workspace !== 'search') selectWorkspace('search');
		artistFilter = artist;
		artistFilterMeta = null;
		query = artist;
		searchFocused = false;
		artistFilterLiveMessage = t('discovery.artistChipApplied', { artist });
		void runSearch(artist, { artist });
	}

	function removeArtistFilter() {
		const nextQuery = (submittedQuery || query).trim();
		artistFilter = null;
		artistFilterMeta = null;
		artistFilterLiveMessage = t('discovery.artistChipRemoved');
		if (nextQuery) {
			query = nextQuery;
			void runSearch(nextQuery, { artist: null });
		} else {
			resetSearchState();
		}
	}

	function chooseCollectionSuggestion(track: CollectionTrack) {
		query = track.title;
		searchFocused = false;
		dismissKeyboard();
		closeSuggestions();
		queueCollectionTrackAction(track);
	}

	function chooseRecentSearch(term: string) {
		query = term;
		searchFocused = false;
		dismissKeyboard();
		closeSuggestions();
		submitSearch();
	}

	async function resolveSearchUrl(rawUrl: string) {
		const url = rawUrl.trim();
		cancelScheduledLoadMore();
		clearPendingQualityQueue();
		const seq = ++searchSeq;
		submittedQuery = url;
		submittedArtist = null;
		artistFilter = null;
		artistFilterMeta = null;
		searchRefreshedNotice = false;
		cursorRestartAttempted = false;
		providerFilter = 'all';
		results = [];
		nextCursor = null;
		searched = true;
		searching = true;
		urlResolving = true;
		loadingMore = false;
		loadMoreError = null;
		searchError = null;
		searchLoadMorePaused = false;
		seenSearchCursors = new Set();
		try {
			const item = await resolveMusicUrl(url);
			if (disposed || seq !== searchSeq) return;
			results = item && item.provider && item.source_id ? [item] : [];
			searched = true;
			searching = false;
			urlResolving = false;
			searchLiveMessage = item?.title
				? `Resolved link: ${item.title}`
				: 'No track found for this link.';
			if (item?.quality) {
				const key = `${item.provider}:${item.source_id}`;
				qualityCache = { ...qualityCache, [key]: item.quality };
			}
		} catch (err) {
			if (disposed || seq !== searchSeq) return;
			searching = false;
			urlResolving = false;
			results = [];
			searchError = errorMessage(err);
		}
	}

	function submitSearch() {
		const trimmed = query.trim();
		if (!trimmed) {
			focusSearch();
			return;
		}
		searchFocused = false;
		dismissKeyboard();
		closeSuggestions();
		selectWorkspace('search');
		if (detectMediaUrl(trimmed)) {
			void resolveSearchUrl(trimmed);
			return;
		}
		void runSearch(trimmed);
	}

	async function openResolvedMediaUrlAction(url: string) {
		try {
			await openMediaExternalUrl(url);
		} catch (err) {
			toasts.error(t('search.externalOpenError'), errorMessage(err));
		}
	}

	async function checkSharedUrlAction() {
		if (sharedUrlBusy) return;
		sharedUrlBusy = true;
		try {
			const shared = await takeSharedUrl();
			if (disposed || !shared) return;
			const detected = detectMediaUrl(shared);
			if (!detected) return;
			const item = await resolveMusicUrl(detected.url);
			if (disposed || !item || !item.provider || !item.source_id) return;
			selectWorkspace('search');
			query = item.title || detected.url;
			submittedQuery = detected.url;
			submittedArtist = null;
			artistFilter = null;
			artistFilterMeta = null;
			results = [item];
			nextCursor = null;
			searched = true;
			searching = false;
			searchError = null;
			providerFilter = 'all';
			searchLiveMessage = `Shared link: ${item.title}`;
			if (item.quality) {
				const key = `${item.provider}:${item.source_id}`;
				qualityCache = { ...qualityCache, [key]: item.quality };
			}
			if (deriveResultQueueState(item, null, snapshot, submittingKey) === 'idle') {
				addTrack(item);
			}
		} catch (err) {
			if (!disposed) {
				toasts.error(t('queue.sharedUrlError'), errorMessage(err));
			}
		} finally {
			if (!disposed) sharedUrlBusy = false;
		}
	}

	async function runSearch(
		raw: string,
		options: {
			artist?: string | null;
			preserveNotice?: boolean;
			isCursorRestart?: boolean;
			remember?: boolean;
		} = {}
	) {
		const trimmed = raw.trim();
		if (!trimmed) return;
		const artist = normalizeArtistFilter(
			options.artist !== undefined ? options.artist : artistFilter
		);
		cancelScheduledLoadMore();
		clearPendingQualityQueue();
		const seq = ++searchSeq;
		submittedQuery = trimmed;
		submittedArtist = artist;
		artistFilter = artist;
		if (artist === null) artistFilterMeta = null;
		if (!options.preserveNotice) searchRefreshedNotice = false;
		if (!options.isCursorRestart) cursorRestartAttempted = false;
		if (options.remember !== false) rememberSearch(trimmed);
		searching = true;
		loadingMore = false;
		loadMoreError = null;
		searchLoadMorePaused = false;
		seenSearchCursors = new Set();
		lastLoadMoreAt = 0;
		searchError = null;
		results = [];
		nextCursor = null;
		searched = false;
		collapsedAlbumKeys = new Set();
		qualityLiveMessage = '';
		searchLiveMessage = artist
			? t('search.loadingArtistStatus', { artist })
			: t('search.loadingStatus', { query: trimmed });
		if (youtubeUnavailable) {
			if (providerFilter !== 'soundcloud') {
				providerFilter = 'soundcloud';
				providerForcedByHealth = true;
			}
		} else {
			providerFilter = 'all';
			providerForcedByHealth = false;
		}
		void tick().then(() => mainEl?.scrollTo({ top: 0 }));
		try {
			const page = await searchMusicPage(trimmed, null, SEARCH_PAGE_SIZE, artist);
			if (disposed || seq !== searchSeq) return;
			const incoming = Array.isArray(page.results) ? page.results : [];
			results = mergeSearchResults([], incoming).items;
			nextCursor = normalizeSearchCursor(page.next_cursor);
			searched = true;
			rememberResultDurations(incoming);
			searchLiveMessage = resultsLiveMessage(results.length);
		} catch (err) {
			if (disposed || seq !== searchSeq) return;
			searchError = searchErrorText(err);
			searchLiveMessage = searchError;
			results = [];
			nextCursor = null;
			searched = true;
		} finally {
			if (seq === searchSeq) {
				searching = false;
				scheduleSearchAutoFill();
			}
		}
	}

	async function loadMore(options: { auto?: boolean } = {}) {
		if (loadingMore || searching || !nextCursor || !submittedQuery) return;
		if (options.auto) {
			if (loadMoreError || searchLoadMorePaused) return;
			const elapsed = Date.now() - lastLoadMoreAt;
			if (elapsed < LOAD_MORE_MIN_INTERVAL_MS) {
				if (!loadMoreTimer) {
					loadMoreTimer = setTimeout(() => {
						loadMoreTimer = undefined;
						if (!disposed && workspace === 'search') void loadMore({ auto: true });
					}, LOAD_MORE_MIN_INTERVAL_MS - elapsed);
				}
				return;
			}
		} else if (loadMoreTimer) {
			clearTimeout(loadMoreTimer);
			loadMoreTimer = undefined;
		}
		const seq = searchSeq;
		const artist = submittedArtist;
		let cursor = nextCursor;
		let addedTotal = 0;
		let pagesFetched = 0;
		loadingMore = true;
		lastLoadMoreAt = Date.now();
		loadMoreError = null;
		searchLoadMorePaused = false;
		try {
			while (pagesFetched < MAX_EMPTY_SEARCH_PAGES_PER_LOAD) {
				pagesFetched += 1;
				seenSearchCursors.add(cursor);
				const page = await searchMusicPage(submittedQuery, cursor, SEARCH_PAGE_SIZE, artist);
				if (disposed || seq !== searchSeq) return;
				const incoming = Array.isArray(page.results) ? page.results : [];
				const { items, added } = mergeSearchResults(results, incoming);
				results = items;
				addedTotal += added;
				rememberResultDurations(incoming);
				const next = normalizeSearchCursor(page.next_cursor);
				if (!next || next === cursor || seenSearchCursors.has(next)) {
					nextCursor = null;
					break;
				}
				nextCursor = next;
				if (added > 0) break;
				cursor = next;
				if (pagesFetched >= MAX_EMPTY_SEARCH_PAGES_PER_LOAD) {
					// Keep the cursor, but require an explicit retry instead of spinning forever.
					searchLoadMorePaused = true;
					break;
				}
			}
		} catch (err) {
			if (disposed || seq !== searchSeq) return;
			if (isCursorExpiredError(err) && !cursorRestartAttempted) {
				cursorRestartAttempted = true;
				searchRefreshedNotice = true;
				searchLiveMessage = t('search.resultsRefreshedDetail');
				const restartQuery = submittedQuery;
				const restartArtist = submittedArtist;
				void runSearch(restartQuery, {
					artist: restartArtist,
					preserveNotice: true,
					isCursorRestart: true,
					remember: false
				});
				return;
			}
			loadMoreError = isCursorExpiredError(err) ? t('search.cursorExpired') : searchErrorText(err);
		} finally {
			if (seq === searchSeq) {
				loadingMore = false;
				if (!loadMoreError && !searchLoadMorePaused && addedTotal > 0) {
					scheduleSearchAutoFill();
				}
			}
		}
	}

	function handleMainScroll(event: Event) {
		if (workspace !== 'search') return;
		if (loadingMore || searching || loadMoreError || searchLoadMorePaused || !nextCursor) {
			return;
		}
		const node = event.currentTarget as HTMLElement;
		if (node.scrollHeight - node.scrollTop - node.clientHeight >= LOAD_MORE_SCROLL_THRESHOLD) {
			if (loadMoreTimer) {
				clearTimeout(loadMoreTimer);
				loadMoreTimer = undefined;
			}
			return;
		}
		if (loadMoreRaf != null || loadMoreTimer) return;
		if (typeof requestAnimationFrame === 'function') {
			loadMoreRaf = requestAnimationFrame(() => {
				loadMoreRaf = null;
				if (workspace !== 'search') return;
				if (!isSearchNearBottom()) return;
				void loadMore({ auto: true });
			});
		} else {
			void loadMore({ auto: true });
		}
	}

	$effect(() => {
		if (workspace !== 'search') return;
		// Re-check the sentinel after result or filter changes so short pages keep filling.
		void results.length;
		void filteredResults.length;
		void nextCursor;
		if (hasMoreResults && !searchLoadMorePaused) scheduleSearchAutoFill();
	});

	$effect(() => {
		if (workspace !== 'search' || !hasMoreResults || searchLoadMorePaused) return;
		const sentinel = searchSentinelEl;
		const root = mainEl;
		if (!sentinel || !root || typeof IntersectionObserver !== 'function') return;
		const observer = new IntersectionObserver(
			(entries) => {
				if (entries.some((entry) => entry.isIntersecting)) {
					void loadMore({ auto: true });
				}
			},
			{
				root,
				rootMargin: `0px 0px ${LOAD_MORE_SCROLL_THRESHOLD}px 0px`,
				threshold: 0
			}
		);
		observer.observe(sentinel);
		return () => observer.disconnect();
	});

	const MAX_PROPOSAL_TITLE_CHARS = 120;

	function truncateProposalTitle(value: string): string {
		const clean = value.replace(/[\u0000-\u001f\u007f]/g, ' ').trim();
		const chars = Array.from(clean);
		if (chars.length === 0) return 'Untitled';
		if (chars.length <= MAX_PROPOSAL_TITLE_CHARS) return chars.join('');
		return `${chars.slice(0, MAX_PROPOSAL_TITLE_CHARS - 1).join('')}…`;
	}

	const QUEUE_ADD_TIMEOUT_MS = 15_000;

	function queueStateLabel(state: QueueButtonState): string {
		switch (state) {
			case 'submitting':
				return t('queue.adding');
			case 'queued':
				return t('queue.queued');
			case 'playing':
				return t('queue.playing');
			default:
				return t('queue.add');
		}
	}

	function queueStateAria(title: string, state: QueueButtonState): string {
		switch (state) {
			case 'submitting':
				return t('queue.addingAria', { title });
			case 'queued':
				return t('queue.queuedAria', { title });
			case 'playing':
				return t('queue.playingAria', { title });
			default:
				return t('queue.addAria', { title });
		}
	}

	function replayStateLabel(state: QueueButtonState, blocked: boolean): string {
		if (blocked) return t('queue.offline');
		switch (state) {
			case 'submitting':
				return t('queue.adding');
			case 'queued':
				return t('queue.queued');
			case 'playing':
				return t('queue.playing');
			default:
				return t('queue.replay');
		}
	}

	async function queueTrack(
		provider: string,
		sourceId: string,
		title: string,
		options: {
			durationSecs?: number | null;
			artist?: string | null;
			errorTitle?: string;
			successTitle?: string;
			offlineSensitive?: boolean;
		} = {}
	) {
		const key = `${provider}:${sourceId}`;
		if (submittingKey === key) return;
		const state = queueState(provider, sourceId);
		if (state === 'playing' || state === 'queued') {
			toasts.info(
				state === 'playing' ? t('queue.alreadyPlaying') : t('queue.alreadyQueued'),
				title
			);
			return;
		}
		if (submittingKey != null) return;
		submittingKey = key;
		let timeoutHandle: ReturnType<typeof setTimeout> | undefined;
		try {
			const proposalTitle = truncateProposalTitle(title);
			const next = await Promise.race([
				hostAddTrack(provider, sourceId, proposalTitle, cleanArtist(options.artist) ?? null),
				new Promise<never>((_resolve, reject) => {
					timeoutHandle = setTimeout(
						() => reject(new Error('queue-add-timeout')),
						QUEUE_ADD_TIMEOUT_MS
					);
				})
			]);
			if (disposed) return;
			snapshot = next;
			if (options.durationSecs != null && options.durationSecs > 0) {
				knownDurations = { ...knownDurations, [key]: options.durationSecs };
			}
			toasts.success(options.successTitle ?? t('queue.added'), title);
		} catch (err) {
			if (disposed) return;
			const timedOut = err instanceof Error && err.message === 'queue-add-timeout';
			if (timedOut) {
				toasts.error(t('queue.timeoutTitle'), t('queue.timeoutDetail'));
			} else if (options.offlineSensitive) {
				toasts.error(
					options.errorTitle ?? t('queue.couldNotReplay'),
					t('queue.offlineReplayDetail')
				);
			} else {
				toasts.error(options.errorTitle ?? t('queue.couldNotAdd'), err);
			}
		} finally {
			if (timeoutHandle) clearTimeout(timeoutHandle);
			if (submittingKey === key) submittingKey = null;
		}
	}

	function addTrack(item: MusicSearchResult, sourceOverride?: SearchSource | null) {
		dismissKeyboard();
		const source =
			sourceOverride ?? selectSourceForResult(item, selectedSourceKeys[resultIdentity(item)]);
		if (deriveResultQueueState(item, source, snapshot, submittingKey) !== 'idle') return;
		void queueTrack(source.provider, source.source_id, item.title, {
			durationSecs: item.duration_secs,
			artist: cleanArtist(item.artist) ?? null
		});
	}

	function replayHistoryEntry(entry: TrackHistoryEntry) {
		dismissKeyboard();
		if (!entry.cached && !browserOnline) {
			toasts.warning(t('queue.offlineReplayTitle'), t('queue.offlineReplayDetail'));
			return;
		}
		void queueTrack(entry.provider, entry.source_id, entry.title, {
			artist: cleanArtist(entry.artist) ?? null,
			errorTitle: t('queue.couldNotReplay'),
			successTitle: t('queue.replayAdded'),
			offlineSensitive: !entry.cached
		});
	}

	async function removePendingProposalAction(proposal: PendingProposalView) {
		if (removingProposalId) return;
		removingProposalId = proposal.proposal_id;
		try {
			snapshot = await removePendingProposal(proposal.proposal_id);
		} catch (err) {
			toasts.error("Couldn't remove that track", err);
		} finally {
			removingProposalId = null;
		}
	}

	// -----------------------------------------------------------------------
	// Sounds / collection library
	// -----------------------------------------------------------------------

	function collectionDeltaTracks(delta: CollectionMetadataDelta): CollectionTrack[] {
		if (!delta || !Array.isArray(delta.tracks)) return [];
		return delta.tracks
			.map((track) => normalizeCollectionTrack(track))
			.filter((track): track is CollectionTrack => track !== null);
	}

	function applyCollectionProgress(summary: CollectionSummary) {
		if (!summary || typeof summary !== 'object') return;
		if (typeof summary.pending_count !== 'number' || typeof summary.analyzing_count !== 'number') {
			return;
		}
		if (!collection) {
			const deferredRevision =
				typeof deferredCollectionProgress?.revision === 'number'
					? deferredCollectionProgress.revision
					: 0;
			if (!isStaleCollectionRevision(summary.revision, deferredRevision)) {
				deferredCollectionProgress = summary;
			}
			return;
		}
		if (isStaleCollectionRevision(summary.revision, collectionEventRevision)) return;
		collectionEventRevision = advanceCollectionRevision(summary.revision, collectionEventRevision);
		collectionProgress = summary;
	}

	function flushPendingCollectionMetadataTracks() {
		if (pendingCollectionMetadataTracks.size === 0 || !collection) return;
		if (workspace !== 'sounds') return;
		if (collectionMetadataFlushTimer) {
			clearTimeout(collectionMetadataFlushTimer);
			collectionMetadataFlushTimer = undefined;
		}
		if (!Array.isArray(collection.tracks) || collection.tracks.length === 0) return;
		const updates = [...pendingCollectionMetadataTracks.values()]
			.sort((left, right) => left.revision - right.revision)
			.map((entry) => entry.track);
		pendingCollectionMetadataTracks = new Map();
		const tracks = mergeCollectionTrackUpdates(collection.tracks, updates, {
			appendMissing: false
		});
		if (tracks !== collection.tracks) collection = { ...collection, tracks };
	}

	function scheduleCollectionMetadataFlush() {
		if (collectionMetadataFlushTimer) return;
		collectionMetadataFlushTimer = setTimeout(() => {
			collectionMetadataFlushTimer = undefined;
			flushPendingCollectionMetadataTracks();
		}, 750);
	}

	function applyCollectionMetadataDelta(delta: CollectionMetadataDelta) {
		if (!delta || typeof delta !== 'object') return;
		if (!collection) return;
		if (isStaleCollectionRevision(delta.revision, collectionEventRevision)) return;
		if (workspace !== 'sounds') {
			collectionEventRevision = advanceCollectionRevision(delta.revision, collectionEventRevision);
			return;
		}
		const tracks = collectionDeltaTracks(delta);
		if (tracks.length === 0) return;
		collectionEventRevision = advanceCollectionRevision(delta.revision, collectionEventRevision);
		const revision =
			typeof delta.revision === 'number' && Number.isFinite(delta.revision)
				? delta.revision
				: collectionEventRevision;
		if (collectionPageItems.length > 0) {
			const updatedPage = mergeCollectionTrackUpdates(collectionPageItems, tracks, {
				appendMissing: false
			});
			if (updatedPage !== collectionPageItems) collectionPageItems = updatedPage;
		}
		if (collection && (collection.tracks?.length ?? 0) > 0) {
			for (const track of tracks) {
				pendingCollectionMetadataTracks.set(track.key, { track, revision });
			}
			scheduleCollectionMetadataFlush();
		}
	}

	function applyCollectionSnapshot(next: CollectionSnapshot) {
		if (!next || typeof next !== 'object') return;
		const eventRevision =
			typeof next.revision === 'number' && Number.isFinite(next.revision) ? next.revision : null;
		if (isStaleCollectionRevision(eventRevision, collectionEventRevision)) return;
		const incomingTracks = Array.isArray(next.tracks) ? next.tracks : null;
		if (incomingTracks) {
			if (collectionMetadataFlushTimer) {
				clearTimeout(collectionMetadataFlushTimer);
				collectionMetadataFlushTimer = undefined;
			}
			pendingCollectionMetadataTracks = new Map();
		}
		const previous = collection;
		const merged = mergeCollectionSnapshot(previous, next);
		if (!merged) return;
		collection = merged;
		collectionProgress = null;
		collectionEventRevision = advanceCollectionRevision(eventRevision, collectionEventRevision);
		const deferred = deferredCollectionProgress;
		deferredCollectionProgress = null;
		if (deferred && !isStaleCollectionRevision(deferred.revision, collectionEventRevision)) {
			collectionEventRevision = advanceCollectionRevision(
				deferred.revision,
				collectionEventRevision
			);
			collectionProgress = deferred;
		}
		collectionLoading = false;
		collectionError = null;
		if (incomingTracks && incomingTracks.length > 0 && collectionPageItems.length > 0) {
			const byKey = new Map(incomingTracks.map((track) => [track.key, track]));
			collectionPageItems = collectionPageItems.map((track) => byKey.get(track.key) ?? track);
		}
		if (collectionServerSupported !== true && incomingTracks) {
			if (
				collectionStyle !== 'all' &&
				!incomingTracks.some((track) => track.style_tags.includes(collectionStyle))
			) {
				collectionStyle = 'all';
			}
			if (
				collectionArtist !== 'all' &&
				!incomingTracks.some((track) => (track.artist?.trim() ?? '') === collectionArtist)
			) {
				collectionArtist = 'all';
			}
			if (
				collectionAlbum !== 'all' &&
				!incomingTracks.some((track) => (track.album?.trim() ?? '') === collectionAlbum)
			) {
				collectionAlbum = 'all';
			}
			if (
				collectionGenre !== 'all' &&
				!incomingTracks.some((track) => (track.genre?.trim() ?? '') === collectionGenre)
			) {
				collectionGenre = 'all';
			}
		}
		const previousRevision = collectionPageRevision;
		const eventHasRevision = eventRevision != null;
		const nextRevision = eventRevision ?? previousRevision;
		collectionPageRevision = nextRevision;
		const revisionChanged = eventHasRevision && nextRevision !== previousRevision;
		if (
			collectionServerSupported !== false &&
			collectionPageLoaded &&
			workspace === 'sounds' &&
			(revisionChanged ||
				(!eventHasRevision && (incomingTracks == null || incomingTracks.length === 0)))
		) {
			scheduleCollectionRefresh();
		}
	}

	async function loadCollection(options: { silent?: boolean } = {}) {
		if (!options.silent) collectionLoading = true;
		collectionError = null;
		try {
			const next = await getCollection();
			if (!disposed) applyCollectionSnapshot(next);
		} catch (err) {
			if (!disposed) {
				collectionError = errorMessage(err);
				collectionLoading = false;
			}
		}
	}

	function buildCollectionQuery(offset: number): CollectionQuery {
		const { from, to } = collectionEffectiveYear;
		return {
			query: collectionQuery.trim(),
			origin:
				collectionOrigin === 'cache' || collectionOrigin === 'folder' ? collectionOrigin : 'all',
			liked_only: collectionLikedOnly,
			style: collectionStyle === 'all' ? null : collectionStyle,
			artist: collectionArtist === 'all' ? null : collectionArtist,
			album: collectionAlbum === 'all' ? null : collectionAlbum,
			genre: collectionGenre === 'all' ? null : collectionGenre,
			year_from: from,
			year_to: to,
			format: collectionFormat === 'all' ? null : collectionFormat,
			sort: collectionSort,
			limit: COLLECTION_PAGE_SIZE,
			offset
		};
	}

	async function loadCollectionFilterOptions() {
		if (collectionServerSupported === false) return;
		const options = await getCollectionFilterOptions();
		if (!disposed && options) collectionServerFilterOptions = options;
	}

	async function refreshCollectionQuery(options: { append?: boolean; silent?: boolean } = {}) {
		if (collectionServerSupported === false) return;
		const append = Boolean(options.append);
		if (append && collectionServerLoadingMore) return;
		const offset = append ? collectionPageItems.length : 0;
		const seq = ++collectionQuerySeq;
		if (append) {
			collectionServerLoadingMore = true;
			collectionServerLoading = false;
		} else {
			collectionServerLoadingMore = false;
			if (!options.silent) collectionServerLoading = true;
			collectionServerError = null;
		}
		try {
			const page = await queryCollection(buildCollectionQuery(offset));
			if (disposed || seq !== collectionQuerySeq) return;
			collectionServerSupported = true;
			collectionPageLoaded = true;
			collectionServerError = null;
			collectionPageTotal = page.total;
			if (page.revision != null) collectionPageRevision = page.revision;
			collectionPageItems = append
				? mergeCollectionPageItems(collectionPageItems, page.items)
				: page.items;
			if (workspace === 'sounds' && pendingCollectionMetadataTracks.size > 0) {
				const pendingTracks = [...pendingCollectionMetadataTracks.values()].map(
					(entry) => entry.track
				);
				const replayed = mergeCollectionTrackUpdates(collectionPageItems, pendingTracks, {
					appendMissing: false
				});
				if (replayed !== collectionPageItems) collectionPageItems = replayed;
			}
			collectionPageHasMore =
				page.has_more ??
				(page.next_offset != null
					? page.items.length > 0
					: offset + page.items.length < page.total);
		} catch (err) {
			if (disposed || seq !== collectionQuerySeq) return;
			if (isUnsupportedCommandError(err)) {
				collectionServerSupported = false;
				collectionPageLoaded = false;
				collectionServerError = null;
			} else {
				collectionServerError = errorMessage(err);
			}
		} finally {
			if (!disposed && seq === collectionQuerySeq) {
				collectionServerLoading = false;
				collectionServerLoadingMore = false;
			}
		}
	}

	function scheduleCollectionQuery() {
		collectionFallbackLimit = COLLECTION_PAGE_SIZE;
		if (collectionQueryTimer) {
			clearTimeout(collectionQueryTimer);
			collectionQueryTimer = undefined;
		}
		if (collectionServerSupported === false) return;
		collectionQueryTimer = setTimeout(() => {
			collectionQueryTimer = undefined;
			if (disposed) return;
			void refreshCollectionQuery({ silent: collectionPageLoaded });
		}, 300);
	}

	function applyCollectionFilterChange() {
		collectionFallbackLimit = COLLECTION_PAGE_SIZE;
		if (collectionQueryTimer) {
			clearTimeout(collectionQueryTimer);
			collectionQueryTimer = undefined;
		}
		if (collectionServerSupported === false) return;
		void refreshCollectionQuery({ silent: collectionPageLoaded });
	}

	function scheduleCollectionRefresh() {
		if (collectionServerSupported === false) return;
		if (collectionRefreshTimer) clearTimeout(collectionRefreshTimer);
		collectionRefreshTimer = setTimeout(() => {
			collectionRefreshTimer = undefined;
			if (disposed || collectionServerSupported === false) return;
			void refreshCollectionQuery({ silent: true });
		}, 400);
	}

	async function loadMoreCollectionAction() {
		if (collectionServerLoading || collectionServerLoadingMore || !collectionHasMore) return;
		if (collectionUsingServerQuery) {
			await refreshCollectionQuery({ append: true, silent: true });
		} else {
			collectionFallbackLimit += COLLECTION_PAGE_SIZE;
		}
	}

	function removeCollectionFilter(key: CollectionFilterKey) {
		switch (key) {
			case 'query':
				collectionQuery = '';
				break;
			case 'liked':
				collectionLikedOnly = false;
				break;
			case 'origin':
				collectionOrigin = 'all';
				break;
			case 'style':
				collectionStyle = 'all';
				break;
			case 'artist':
				collectionArtist = 'all';
				break;
			case 'album':
				collectionAlbum = 'all';
				break;
			case 'genre':
				collectionGenre = 'all';
				break;
			case 'year':
				collectionYearFrom = '';
				collectionYearTo = '';
				break;
			case 'format':
				collectionFormat = 'all';
				break;
			case 'sort':
				collectionSort = 'title';
				break;
		}
		applyCollectionFilterChange();
	}

	function collectionFilterSelectChange(
		event: Event,
		field: 'origin' | 'style' | 'artist' | 'album' | 'genre' | 'format' | 'sort'
	) {
		const value = (event.currentTarget as HTMLSelectElement).value;
		switch (field) {
			case 'origin':
				collectionOrigin = value;
				break;
			case 'style':
				collectionStyle = value;
				break;
			case 'artist':
				collectionArtist = value;
				break;
			case 'album':
				collectionAlbum = value;
				break;
			case 'genre':
				collectionGenre = value;
				break;
			case 'format':
				collectionFormat = value;
				break;
			case 'sort':
				collectionSort = value as CollectionSort;
				break;
		}
		applyCollectionFilterChange();
	}

	function collectionYearInput(event: Event, field: 'from' | 'to') {
		const value = (event.currentTarget as HTMLInputElement).value;
		if (field === 'from') collectionYearFrom = value;
		else collectionYearTo = value;
		scheduleCollectionQuery();
	}

	function collectionQueryInput(event: Event) {
		collectionQuery = (event.currentTarget as HTMLInputElement).value;
		scheduleCollectionQuery();
	}

	function clearCollectionQuery() {
		collectionQuery = '';
		applyCollectionFilterChange();
	}

	function toggleCollectionLikedFilter() {
		collectionLikedOnly = !collectionLikedOnly;
		applyCollectionFilterChange();
	}

	async function toggleCollectionTrackLike(track: CollectionTrack) {
		if (collectionLikeBusyKey) return;
		collectionLikeBusyKey = track.key;
		const previousLiked = trackLiked(track);
		const previousCount = trackLikeCount(track);
		try {
			const outcome = await toggleTrackLike(track.provider, track.source_id);
			if (disposed) return;
			if (outcome.snapshot) snapshot = outcome.snapshot;
			const nextLiked = outcome.liked ?? !previousLiked;
			const nextCount =
				outcome.likeCount ??
				Math.max(0, previousCount + (nextLiked === previousLiked ? 0 : nextLiked ? 1 : -1));
			const patchTrack = (item: CollectionTrack): CollectionTrack =>
				item.key === track.key ? { ...item, liked: nextLiked, like_count: nextCount } : item;
			collectionPageItems = collectionPageItems.map(patchTrack);
			if (collection) {
				collection = {
					...collection,
					tracks: collection.tracks ? collection.tracks.map(patchTrack) : collection.tracks
				};
			}
			history = history.map((entry) =>
				entry.provider === track.provider && entry.source_id === track.source_id
					? { ...entry, liked: nextLiked, like_count: nextCount }
					: entry
			);
			if (collectionLikedOnly && !nextLiked && collectionUsingServerQuery) {
				void refreshCollectionQuery({ silent: true });
			}
		} catch (err) {
			if (!disposed) toasts.error("Couldn't update that like", err);
		} finally {
			if (!disposed) collectionLikeBusyKey = null;
		}
	}

	function friendlyCollectionError(err: unknown): string {
		const raw = errorMessage(err).trim();
		const lower = raw.toLowerCase();
		if (
			/revoked|lost.*permission|permission.*(?:denied|lost|revoked)|securityexception/.test(lower)
		) {
			return 'Folder access was revoked. Pick the folder again to re-authorize it.';
		}
		if (/non[- ]?seekable|not seekable|unsupported provider|not supported/.test(lower)) {
			return "This storage provider isn't supported for direct playback. Choose a local storage folder.";
		}
		if (
			/picker.*(?:failed|unavailable)|no.*(?:folder picker|activity)|activity.*not found/.test(
				lower
			)
		) {
			return "Couldn't open the system folder picker. Try again from the device Files app.";
		}
		if (!raw || /panic|poison|__TAURI|invoke|TypeError|stack backtrace/i.test(raw)) {
			return "Couldn't add the selected folders. Try again.";
		}
		const singleLine = raw.replace(/\s+/g, ' ').trim();
		return singleLine.length > 140 ? `${singleLine.slice(0, 139)}…` : singleLine;
	}

	function collectionFolderScanSignature(snapshot: CollectionSnapshot | null | undefined): string {
		return JSON.stringify(
			(snapshot?.folders ?? []).map((folder) => [
				folder.id,
				folder.scan_state ?? 'idle',
				folder.scan_progress ?? null
			])
		);
	}

	async function pickCollectionFoldersAction() {
		if (collectionPickBusy) return;
		dismissKeyboard();
		collectionPickBusy = true;
		collectionPickError = null;
		const previous = collection;
		try {
			const next = await pickCollectionFolders();
			if (disposed) return;
			const changed =
				!previous ||
				(previous.folders?.length ?? 0) !== (next.folders?.length ?? 0) ||
				(previous.tracks?.length ?? 0) !== (next.tracks?.length ?? 0) ||
				JSON.stringify(previous.folders) !== JSON.stringify(next.folders) ||
				collectionFolderScanSignature(previous) !== collectionFolderScanSignature(next);
			applyCollectionSnapshot(next);
			if (collectionServerSupported !== false) scheduleCollectionRefresh();
			if (changed) {
				if (tagReadingState === 'stopped') tagReadingState = 'running';
				collectionManualPath = '';
				collectionPathOpen = false;
				collectionPickError = null;
				if (collectionFoldersOpen) closeCollectionFoldersDialog();
				toasts.success('Music folders updated', t('collection.folder.importToastDetail'));
			}
		} catch (err) {
			if (disposed) return;
			const message = friendlyCollectionError(err);
			collectionPickError = message;
			toasts.error("Couldn't add music folders", message);
		} finally {
			if (!disposed) collectionPickBusy = false;
		}
	}

	async function addCollectionPathAction() {
		const path = collectionManualPath.trim();
		if (!path || collectionAddPathBusy) return;
		collectionAddPathBusy = true;
		try {
			const next = await addCollectionFolder(path);
			if (disposed) return;
			applyCollectionSnapshot(next);
			if (collectionServerSupported !== false) scheduleCollectionRefresh();
			if (tagReadingState === 'stopped') tagReadingState = 'running';
			collectionManualPath = '';
			collectionPathOpen = false;
			collectionPickError = null;
			if (collectionFoldersOpen) closeCollectionFoldersDialog();
			toasts.success('Folder added', t('collection.folder.addToastDetail'));
		} catch (err) {
			if (!disposed) toasts.error("Couldn't add that folder", err);
		} finally {
			if (!disposed) collectionAddPathBusy = false;
		}
	}

	async function rescanCollectionFolderAction(folder: CollectionFolder) {
		if (collectionFolderBusyId) return;
		collectionFolderBusyId = folder.id;
		try {
			const next = await rescanCollectionFolder(folder.id);
			if (disposed) return;
			applyCollectionSnapshot(next);
			if (collectionServerSupported !== false) scheduleCollectionRefresh();
			if (tagReadingState === 'stopped') tagReadingState = 'running';
			toasts.success('Folder rescanned', folder.name);
		} catch (err) {
			if (!disposed) toasts.error("Couldn't rescan that folder", err);
		} finally {
			if (!disposed) collectionFolderBusyId = null;
		}
	}

	async function confirmRemoveFolderAction() {
		const folder = confirmRemoveFolder;
		if (!folder || removeFolderBusy) return;
		removeFolderBusy = true;
		try {
			const next = await removeCollectionFolder(folder.id);
			if (disposed) return;
			applyCollectionSnapshot(next);
			if (collectionServerSupported !== false) scheduleCollectionRefresh();
			confirmRemoveFolder = null;
			void tick().then(() => {
				if (collectionFoldersOpen) collectionFoldersCloseEl?.focus();
			});
			toasts.info('Folder removed', `${folder.name} and its files stay on disk.`);
		} catch (err) {
			if (!disposed) toasts.error("Couldn't remove that folder", err);
		} finally {
			if (!disposed) removeFolderBusy = false;
		}
	}

	async function pauseTagReadingAction() {
		if (tagReadingBusy) return;
		tagReadingBusy = true;
		try {
			const summary = await setTagReadingPaused(true);
			if (disposed) return;
			tagReadingState = 'paused';
			if (summary) applyCollectionProgress(summary);
		} catch (err) {
			if (!disposed) toasts.error("Couldn't pause tag reading", err);
		} finally {
			if (!disposed) tagReadingBusy = false;
		}
	}

	async function resumeTagReadingAction() {
		if (tagReadingBusy) return;
		tagReadingBusy = true;
		try {
			const summary = await setTagReadingPaused(false);
			if (disposed) return;
			tagReadingState = 'running';
			if (summary) applyCollectionProgress(summary);
		} catch (err) {
			if (!disposed) toasts.error("Couldn't resume tag reading", err);
		} finally {
			if (!disposed) tagReadingBusy = false;
		}
	}

	async function stopTagReadingAction() {
		if (tagReadingBusy) return;
		tagReadingBusy = true;
		try {
			const summary = await stopTagReading();
			if (disposed) return;
			tagReadingState = 'stopped';
			if (summary) applyCollectionProgress(summary);
		} catch (err) {
			if (!disposed) toasts.error("Couldn't stop tag reading", err);
		} finally {
			if (!disposed) tagReadingBusy = false;
		}
	}

	async function stopBackgroundAnalysisAction() {
		if (backgroundAnalysisStopBusy) return;
		backgroundAnalysisStopBusy = true;
		try {
			const next = await stopCollectionBackgroundAnalysis();
			if (disposed) return;
			applyCollectionSnapshot(next);
			toasts.success('Background DJ analysis stopped', 'Non-finished tracks are back on demand.');
		} catch (err) {
			if (!disposed) toasts.error("Couldn't stop background DJ analysis", err);
		} finally {
			if (!disposed) backgroundAnalysisStopBusy = false;
		}
	}

	function openCollectionFoldersDialog(openPath = false) {
		if (openPath) collectionPathOpen = true;
		collectionFoldersOpen = true;
		void tick().then(() => collectionFoldersCloseEl?.focus());
	}

	function closeCollectionFoldersDialog() {
		if (removeFolderBusy) return;
		collectionFoldersOpen = false;
		collectionPathOpen = false;
		const target = collectionFoldersTriggerEl;
		void tick().then(() => {
			if (target?.isConnected) target.focus();
		});
	}

	function queueCollectionTrackAction(track: CollectionTrack) {
		dismissKeyboard();
		if (!track.cached) {
			toasts.error(
				"This track isn't available",
				'The file is missing from disk. Rescan the folder or remove it from Sounds.'
			);
			return;
		}
		void queueTrack(track.provider, track.source_id, track.title, {
			durationSecs: track.duration_secs,
			artist: track.artist,
			errorTitle: "Couldn't queue that track"
		});
	}

	function clearCollectionFilters() {
		collectionQuery = '';
		collectionOrigin = 'all';
		collectionStyle = 'all';
		collectionArtist = 'all';
		collectionAlbum = 'all';
		collectionGenre = 'all';
		collectionFormat = 'all';
		collectionYearFrom = '';
		collectionYearTo = '';
		collectionLikedOnly = false;
		collectionSort = 'title';
		applyCollectionFilterChange();
	}

	// -----------------------------------------------------------------------
	// Clipboard
	// -----------------------------------------------------------------------

	async function copyText(value: string, label: string) {
		try {
			await writeClipboard(value);
			toasts.success(`${label} copied`);
		} catch {
			toasts.push('error', "Couldn't copy the link", 'Select and copy it manually instead.');
		}
	}

	async function writeClipboard(value: string) {
		if (navigator.clipboard && typeof navigator.clipboard.writeText === 'function') {
			try {
				await navigator.clipboard.writeText(value);
				return;
			} catch {
				// Fall through to the legacy path below.
			}
		}
		const area = document.createElement('textarea');
		area.value = value;
		area.setAttribute('readonly', '');
		area.style.position = 'fixed';
		area.style.top = '-1000px';
		area.style.opacity = '0';
		document.body.appendChild(area);
		area.select();
		area.setSelectionRange(0, value.length);
		try {
			const ok = document.execCommand('copy');
			if (!ok) throw new Error('copy rejected');
		} finally {
			document.body.removeChild(area);
		}
	}
</script>

<svelte:head>
	<title
		>{snapshot?.party_name && snapshot.party_name !== 'Party Player'
			? `${snapshot.party_name} · Party Player`
			: 'Party Player · Good music, fair turns'}</title
	>
	<meta
		name="description"
		content="Party Player host console — search music, invite guests, manage the room and keep the music flowing."
	/>
</svelte:head>

<svelte:window onkeydown={handleGlobalKeydown} />

{#snippet volumeControl(label: string, showValue: boolean)}
	<VolumeControl
		value={volume}
		oninput={onVolumeInput}
		oncommit={() => void commitVolume()}
		{label}
		{showValue}
	/>
{/snippet}

{#snippet collectionPickErrorBanner(className: string)}
	{#if collectionPickError}
		<div
			role="alert"
			class="flex items-start gap-2 rounded-2xl border border-rose-400/25 bg-rose-500/[0.1] px-3 py-2.5 text-xs leading-relaxed text-rose-100 {className}"
		>
			<TriangleExclamationPoint class="mt-0.5 h-4 w-4 shrink-0 text-rose-200" />
			<p class="min-w-0 flex-1">{collectionPickError}</p>
			<button
				type="button"
				class="flex h-7 w-7 shrink-0 items-center justify-center rounded-full text-rose-100/70 transition hover:bg-rose-500/20 hover:text-white focus-visible:ring-2 focus-visible:ring-rose-300 focus-visible:outline-none"
				onclick={() => (collectionPickError = null)}
				aria-label="Dismiss folder error"
				title="Dismiss"
			>
				<X class="h-3.5 w-3.5" />
			</button>
		</div>
	{/if}
{/snippet}

{#snippet runtimePanelContent()}
	{#if runtime?.preferred_port_fallback}
		<div
			role="status"
			class="flex items-start gap-2.5 rounded-2xl border border-amber-400/25 bg-amber-400/10 px-3 py-2.5 text-amber-50/90"
		>
			<TriangleExclamationPoint class="mt-0.5 h-4 w-4 shrink-0 text-amber-200" />
			<p class="min-w-0 flex-1 text-[11px] leading-relaxed text-amber-100/80">
				{#if runtime.preferred_port}
					Preferred port {runtime.preferred_port} is unavailable
				{:else}
					The preferred guest port is unavailable
				{/if}
				— the party is running on {runtime.info?.port != null
					? `port ${runtime.info.port}`
					: 'an alternate port'}. Reshare the new invite QR/link and reset the preferred port below
				if needed.
			</p>
		</div>
	{/if}
	<div class="flex flex-wrap items-center gap-2">
		{#if partyActive}
			<button
				type="button"
				class={buttonClass('secondary', 'md')}
				onclick={() => (confirmRuntimeAction = 'restart')}
				disabled={runtimeBusy !== null}
				title="Restart the guest server and internet tunnel"
			>
				{#if runtimeBusy === 'restart'}
					<LoaderCircle class="h-4 w-4 animate-spin" />
				{:else}
					<RotateCw class="h-4 w-4" />
				{/if}
				Restart party
			</button>
			<button
				type="button"
				class={buttonClass('danger', 'md')}
				onclick={() => (confirmRuntimeAction = 'stop')}
				disabled={runtimeBusy !== null}
				title="Stop the party and close guest access"
			>
				{#if runtimeBusy === 'stop'}
					<LoaderCircle class="h-4 w-4 animate-spin" />
				{:else}
					<Square class="h-3.5 w-3.5 fill-current" />
				{/if}
				Stop party
			</button>
		{:else}
			<button
				type="button"
				class={buttonClass('primary', 'md')}
				onclick={() => void startPartyAction()}
				disabled={runtimeBusy !== null || !booted}
				title="Start the party and open guest access"
			>
				{#if runtimeBusy === 'start'}
					<LoaderCircle class="h-4 w-4 animate-spin" />
				{:else}
					<Power class="h-4 w-4" />
				{/if}
				Start party
			</button>
		{/if}
		<button
			type="button"
			class={buttonClass('secondary', 'md')}
			onclick={() => (confirmRuntimeAction = 'new-room')}
			disabled={runtimeBusy !== null || !booted}
			title={t('settings.runtime.newRoomButtonTitle')}
		>
			{#if runtimeBusy === 'new-room'}
				<LoaderCircle class="h-4 w-4 animate-spin" />
			{:else}
				<Users class="h-4 w-4" />
			{/if}
			{t('settings.runtime.newRoom')}
		</button>
	</div>

	<div class="mt-3 grid gap-2 sm:mt-4 sm:grid-cols-2 sm:gap-2.5">
		<div
			class="flex items-start gap-3 rounded-2xl border border-white/[0.06] bg-white/[0.025] px-3 py-2.5 sm:px-3.5"
		>
			<span
				class="mt-1.5 h-2 w-2 shrink-0 rounded-full {guestInfo
					? 'bg-emerald-400'
					: runtime?.active
						? 'live-dot bg-amber-400'
						: 'bg-white/20'}"
			></span>
			<div class="min-w-0 flex-1">
				<div class="flex items-center justify-between gap-2">
					<p class="text-xs font-semibold text-white/80">Local network</p>
					<span
						class="text-[11px] font-semibold {guestInfo
							? 'text-emerald-200'
							: runtime?.active
								? 'text-amber-200'
								: 'text-white/35'}"
					>
						{guestInfo ? 'On' : runtime?.active ? 'Starting…' : 'Off'}
					</span>
				</div>
				<p class="mt-0.5 truncate font-mono text-[11px] text-white/45">
					{guestInfo
						? guestInfo.base_url || localBaseUrl
						: runtime?.active
							? 'Opening the guest server…'
							: 'Starts with the party.'}
				</p>
				{#if guestInfo?.mdns_host}
					<p class="mt-1 truncate font-mono text-[10.5px] text-white/35">
						mDNS · {guestInfo.mdns_host}
					</p>
				{/if}
				{#if guestInfo?.mdns_error}
					<p class="mt-1 text-[10.5px] leading-relaxed text-amber-200/70">
						{guestInfo.mdns_error}
					</p>
				{/if}
			</div>
		</div>

		<div
			class="flex items-start gap-3 rounded-2xl border border-white/[0.06] bg-white/[0.025] px-3 py-2.5 sm:px-3.5"
		>
			<span
				class="mt-1.5 h-2 w-2 shrink-0 rounded-full {runtime?.tunnel?.active
					? 'bg-sky-400'
					: runtime?.tunnel?.error
						? 'bg-amber-400'
						: 'bg-white/20'}"
			></span>
			<div class="min-w-0 flex-1">
				<div class="flex items-center justify-between gap-2">
					<p class="text-xs font-semibold text-white/80">Internet · OpenTunnel</p>
					<span
						class="text-[11px] font-semibold {runtime?.tunnel?.active
							? 'text-sky-200'
							: runtime?.tunnel?.error
								? 'text-amber-200'
								: 'text-white/35'}"
					>
						{runtime?.tunnel?.active
							? 'Reachable'
							: runtime?.tunnel?.error
								? 'Unavailable'
								: 'Local only'}
					</span>
				</div>
				{#if runtime?.tunnel?.active}
					{#if publicUrl}
						<p class="mt-0.5 font-mono text-[10.5px] leading-relaxed break-all text-sky-50/70">
							{publicUrl}
						</p>
						<p class="mt-1 text-[10px] leading-relaxed text-white/40">
							If this tunnel URL changes after a restart, reshare the new link or QR code. LAN links
							follow the bound port.
						</p>
					{:else}
						<p class="mt-0.5 text-[11px] text-white/45">Assigning tunnel URL…</p>
					{/if}
				{:else if runtime?.tunnel?.error}
					<p class="mt-0.5 text-[10.5px] leading-relaxed text-amber-100/70">
						{runtime.tunnel.error}
					</p>
				{:else}
					<p class="mt-0.5 text-[10.5px] leading-relaxed text-white/40">
						{runtime?.active
							? 'No tunnel route yet — guests on this Wi-Fi can still join.'
							: 'Starts with the party.'}
					</p>
				{/if}
			</div>
		</div>
	</div>
	{#if runtime?.error}
		<p
			class="mt-2.5 rounded-2xl border border-rose-400/20 bg-rose-500/[0.08] px-3 py-2.5 text-xs leading-relaxed text-rose-100/85 sm:mt-3 sm:px-3.5"
		>
			{runtime.error}
		</p>
	{/if}

	<div class="mt-3 rounded-2xl border border-white/[0.06] bg-white/[0.025] p-3 sm:mt-4 sm:p-4">
		<div class="flex items-start gap-3">
			<span
				class="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border border-amber-400/20 bg-amber-500/10 text-amber-100"
			>
				<KeyRound class="h-4 w-4" />
			</span>
			<div class="min-w-0">
				<p class="text-xs font-semibold text-white/85 sm:text-sm">Host access controls</p>
				<p class="mt-0.5 text-[11px] leading-relaxed text-white/45 sm:text-xs">
					Rotate the invite link to invalidate old QR codes, revoke all guest sessions, or reset the
					saved preferred port.
				</p>
			</div>
		</div>
		<div class="mt-3 flex flex-wrap items-center gap-2">
			<button
				type="button"
				class={buttonClass('secondary', 'sm')}
				onclick={() => (confirmHostAccessAction = 'rotate')}
				disabled={hostActionBusy !== null}
				title="Rotate the invite link and invalidate old links and QR codes"
			>
				{#if hostActionBusy === 'rotate'}
					<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
				{:else}
					<KeyRound class="h-3.5 w-3.5" />
				{/if}
				Rotate invite link
			</button>
			<button
				type="button"
				class={buttonClass('danger', 'sm')}
				onclick={() => (confirmHostAccessAction = 'revoke')}
				disabled={hostActionBusy !== null}
				title="Sign out every guest and require a fresh invite scan"
			>
				{#if hostActionBusy === 'revoke'}
					<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
				{:else}
					<ShieldOff class="h-3.5 w-3.5" />
				{/if}
				Revoke guest sessions
			</button>
			<button
				type="button"
				class={buttonClass('secondary', 'sm')}
				onclick={() => void resetPreferredPortAction()}
				disabled={hostActionBusy !== null}
				title="Forget the saved preferred port; the next start picks a fresh one"
			>
				{#if hostActionBusy === 'reset-port'}
					<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
				{:else}
					<RotateCcw class="h-3.5 w-3.5" />
				{/if}
				Reset preferred port
			</button>
		</div>
		<p class="mt-2 text-[10.5px] leading-relaxed text-white/40">
			Rotating or revoking affects links and guest sessions only; the current party queue and
			playback continue.
		</p>
	</div>
{/snippet}

{#snippet nowWaveform(size: 'sm' | 'md' | 'lg')}
	<Waveform
		peaks={waveformHasPeaks ? waveformPeaks : []}
		progress={progressPct}
		interactive={Boolean(current)}
		disabled={!seekable || audioState === 'loading'}
		loading={waveformLoading}
		{size}
		mixMarkers={nowMixMarkers}
		{durationSecs}
		label="Seek in current track"
		title={seekDisabledReason}
		onseek={(ratio) => {
			if (durationSecs && durationSecs > 0) void seekTo(ratio * durationSecs);
		}}
		onUnavailable={notifySeekUnavailable}
	/>
{/snippet}

{#snippet playbackErrorBanner(className: string)}
	{#if inlinePlaybackError}
		<div
			role="alert"
			class="flex items-start gap-2 rounded-2xl border border-rose-400/25 bg-rose-500/[0.1] px-3 py-2 text-[11.5px] leading-relaxed text-rose-100 {className}"
		>
			<TriangleExclamationPoint class="mt-0.5 h-4 w-4 shrink-0 text-rose-200" />
			<p class="min-w-0 flex-1">{inlinePlaybackError}</p>
			<button
				type="button"
				class="flex h-7 w-7 shrink-0 items-center justify-center rounded-full text-rose-100/70 transition hover:bg-rose-500/20 hover:text-white focus-visible:ring-2 focus-visible:ring-rose-300 focus-visible:outline-none"
				onclick={dismissPlaybackError}
				aria-label="Dismiss playback notice"
				title="Dismiss"
			>
				<X class="h-3.5 w-3.5" />
			</button>
		</div>
	{/if}
{/snippet}

{#snippet transitionChip(compact: boolean)}
	{#if transitionChipView}
		<button
			type="button"
			class="group inline-flex max-w-full min-w-0 items-center gap-1.5 rounded-full border border-white/[0.1] bg-white/[0.045] px-2 py-1 text-left font-semibold transition hover:border-fuchsia-300/30 hover:bg-fuchsia-500/10 hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none {transitionChipView.pending
				? 'text-white/55'
				: 'text-white/75'} {compact ? 'text-[10px]' : 'text-[11px]'}"
			onpointerenter={loadTransitionSheet}
			onfocus={loadTransitionSheet}
			onclick={openTransitionSheet}
			title={transitionChipView.title}
			aria-label="Change transition mix for the next track"
		>
			<Sparkles class="h-3 w-3 shrink-0 text-fuchsia-200" />
			<span class="min-w-0 truncate">{transitionChipView.text}</span>
			{#if transitionChipView.state}
				<span
					class="inline-flex shrink-0 items-center rounded-full border px-1.5 py-0.5 text-[9px] font-bold tracking-wide uppercase {transitionChipView.tone}"
				>
					{transitionChipView.state}
				</span>
			{/if}
		</button>
	{/if}
{/snippet}

{#snippet autoDjToggleChip(compact: boolean)}
	<button
		type="button"
		class="inline-flex shrink-0 items-center gap-1 rounded-full border px-2 py-1 font-semibold transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-50 {autoDjEnabled
			? 'border-fuchsia-300/25 bg-fuchsia-500/10 text-fuchsia-100 hover:border-fuchsia-300/40 hover:bg-fuchsia-500/15'
			: 'border-white/[0.08] bg-white/[0.04] text-white/50 hover:bg-white/[0.07] hover:text-white/75'} {compact
			? 'text-[10px]'
			: 'text-[11px]'}"
		aria-pressed={autoDjEnabled}
		aria-label={autoDjEnabled ? 'Turn Auto-DJ off' : 'Turn Auto-DJ on'}
		title={autoDjEnabled
			? 'Auto-DJ is on — click to turn off automatic mixes and play full tracks'
			: 'Auto-DJ is off — click to turn on'}
		disabled={settingsBusy}
		onclick={toggleAutoDj}
	>
		{#if settingsBusy}
			<LoaderCircle class="h-3 w-3 shrink-0 animate-spin" />
		{:else if autoDjEnabled}
			<Sparkles class="h-3 w-3 shrink-0" />
		{:else}
			<PowerOff class="h-3 w-3 shrink-0" />
		{/if}
		<span class="whitespace-nowrap">Auto-DJ {autoDjEnabled ? 'On' : 'Off'}</span>
	</button>
{/snippet}

{#snippet artistFollowToggle(artist: string, provider: string | null, compact: boolean)}
	{const followed = $derived(isArtistFollowed(artist))}
	{const busy = $derived(followedArtistBusy === artist.trim().toLowerCase())}
	<button
		type="button"
		class="inline-flex shrink-0 items-center gap-1 rounded-full border px-2 font-semibold transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-50 {followed
			? 'border-amber-300/30 bg-amber-400/10 text-amber-100 hover:border-amber-300/40 hover:bg-amber-400/15'
			: 'border-white/[0.1] bg-white/[0.04] text-white/70 hover:border-fuchsia-300/30 hover:bg-fuchsia-500/10 hover:text-white'} {compact
			? 'h-7 text-[10.5px]'
			: 'h-8 px-2.5 text-[11px]'}"
		aria-pressed={followed}
		aria-label={followed
			? t('artists.unfollowAria', { artist })
			: t('artists.followAria', { artist })}
		title={followed
			? t('artists.followingTitle', { artist })
			: t('artists.followTitle', { artist })}
		disabled={followedArtistBusy !== null || followedArtistsLoading}
		onclick={() => toggleArtistFollow(artist, provider)}
	>
		{#if busy}
			<LoaderCircle class="h-3.5 w-3.5 animate-spin" aria-hidden="true" />
		{:else}
			<Star class="h-3.5 w-3.5 {followed ? 'fill-current' : ''}" aria-hidden="true" />
		{/if}
		<span>{followed ? t('artists.following') : t('artists.follow')}</span>
	</button>
{/snippet}

{#snippet searchField(mobile: boolean)}
	<div bind:this={searchWrapEl} class="relative w-full {mobile ? '' : 'mx-auto max-w-[560px]'}">
		<form
			role="search"
			onsubmit={(event) => {
				event.preventDefault();
				submitSearch();
			}}
		>
			<Search
				class="pointer-events-none absolute top-1/2 left-3 h-4 w-4 -translate-y-1/2 text-white/35"
			/>
			<input
				bind:this={searchInputEl}
				value={query}
				type="search"
				maxlength="2048"
				placeholder={t('search.placeholder')}
				autocomplete="off"
				autocapitalize="none"
				autocorrect="off"
				spellcheck="false"
				inputmode="search"
				enterkeyhint="search"
				role="combobox"
				aria-label={t('search.ariaLabel')}
				aria-autocomplete="list"
				aria-controls="master-search-suggestions"
				aria-expanded={hasSuggestionDropdown ||
					(searchFocused && !query.trim() && searchHistory.length > 0)}
				aria-activedescendant={hasSuggestionDropdown && activeSuggestion >= 0
					? `master-search-suggestion-${activeSuggestion}`
					: undefined}
				class="h-10 w-full rounded-2xl border border-white/10 bg-white/[0.05] pl-9 text-sm text-white placeholder:text-white/35 focus:border-fuchsia-300/50 focus:ring-2 focus:ring-fuchsia-400/20 focus:outline-none {query
					? 'pr-10'
					: mobile
						? 'pr-3'
						: 'pr-24'}"
				oninput={handleQueryInput}
				onkeydown={onSearchKeydown}
				onfocus={() => {
					searchFocused = true;
					if (combinedSuggestions.length > 0) suggestionsOpen = true;
				}}
				onblur={() => {
					setTimeout(() => {
						if (searchInputEl && document.activeElement === searchInputEl) return;
						searchFocused = false;
						suggestionsOpen = false;
						activeSuggestion = -1;
						restoreSearchPreview();
					}, 120);
				}}
			/>
			{#if query}
				<button
					type="button"
					class="absolute top-1/2 right-1.5 flex h-7 w-7 -translate-y-1/2 items-center justify-center rounded-full text-white/45 transition hover:bg-white/[0.08] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
					onclick={clearSearch}
					aria-label={t('search.clear')}
					title={t('search.clearTitle')}
				>
					<X class="h-3.5 w-3.5" />
				</button>
			{:else if !mobile}
				<kbd
					class="pointer-events-none absolute top-1/2 right-2.5 hidden -translate-y-1/2 items-center rounded-md border border-white/10 bg-white/[0.05] px-1.5 py-0.5 font-mono text-[10px] font-semibold text-white/40 sm:inline-flex"
					title={t('search.focusHint')}
				>
					Ctrl/Cmd+K
				</kbd>
			{/if}
		</form>

		{#if hasSuggestionDropdown}
			<ul
				id="master-search-suggestions"
				class="absolute inset-x-0 top-full z-50 mt-2 max-h-[calc(100dvh-7rem)] overflow-y-auto overscroll-contain rounded-2xl border border-white/10 bg-[#15111f] p-1.5 shadow-[0_24px_60px_-20px_rgba(0,0,0,0.9)] lg:max-h-[calc(100dvh-5.5rem)]"
				role="listbox"
				aria-label={t('search.suggestionsLabel')}
			>
				{#if collectionSearchSuggestions.length > 0}
					<li
						class="px-3 pt-1 pb-0.5 text-[10px] font-bold tracking-[0.16em] text-white/35 uppercase"
					>
						{t('discovery.suggestions.collection')}
					</li>
					{#each collectionSearchSuggestions as track, index (track.key)}
						<li
							id="master-search-suggestion-{index}"
							role="option"
							aria-selected={index === activeSuggestion}
						>
							<div
								class="rounded-xl transition {index === activeSuggestion
									? 'bg-white/[0.09]'
									: 'hover:bg-white/[0.06]'}"
							>
								<button
									type="button"
									class="flex w-full items-center gap-2.5 rounded-xl px-3 py-1.5 text-left focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
									onmousedown={(event) => event.preventDefault()}
									onclick={() => chooseCollectionSuggestion(track)}
								>
									<span
										class="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg border border-white/[0.07] bg-white/[0.04] {track.origin ===
										'cache'
											? 'text-sky-200'
											: 'text-violet-200'}"
									>
										{#if track.origin === 'cache'}
											<HardDrive class="h-3.5 w-3.5" />
										{:else}
											<FolderOpen class="h-3.5 w-3.5" />
										{/if}
									</span>
									<span class="min-w-0 flex-1">
										<span class="flex min-w-0 items-center gap-1.5">
											<span class="min-w-0 flex-1 truncate text-[13px] font-semibold text-white/90">
												{track.title}
											</span>
											<SearchSourceBadges
												cached={track.origin === 'cache'}
												local={track.origin === 'folder'}
												compact
											/>
										</span>
										<span class="mt-0.5 block truncate text-[10.5px] text-white/45">
											{track.origin === 'cache'
												? t('discovery.origin.cached')
												: t('discovery.origin.local')}
										</span>
									</span>
									<span
										class="shrink-0 rounded-full border border-white/[0.08] bg-white/[0.04] px-1.5 py-0.5 text-[9.5px] font-semibold text-white/45"
									>
										{t('discovery.suggestions.queue')}
									</span>
								</button>
								{#if cleanArtist(track.artist)}
									<div class="flex items-center gap-1.5 px-3 pb-1.5 text-[10.5px] text-white/45">
										<ArtistLink
											artist={track.artist}
											onopen={openArtist}
											class="max-w-full text-white/65"
										/>
									</div>
								{/if}
							</div>
						</li>
					{/each}
				{/if}
				{#if remoteArtistSuggestions.length > 0}
					<li
						class="px-3 pt-1 pb-0.5 text-[10px] font-bold tracking-[0.16em] text-white/35 uppercase {collectionSearchSuggestions.length >
						0
							? 'mt-1 border-t border-white/[0.06] pt-1.5'
							: ''}"
					>
						{t('discovery.suggestions.artists')}
					</li>
					{#each remoteArtistSuggestions as suggestion, artistIndex (artistSuggestionName(suggestion))}
						{const suggestionIndex = $derived(collectionSearchSuggestions.length + artistIndex)}
						{const displayArtist = $derived(artistSuggestionName(suggestion))}
						{const providerNames = $derived(
							artistSuggestionProviders(suggestion).map((provider) => providerLabel(provider))
						)}
						<li
							id="master-search-suggestion-{suggestionIndex}"
							role="option"
							aria-selected={suggestionIndex === activeSuggestion}
						>
							<button
								type="button"
								class="flex w-full items-center gap-2.5 rounded-xl px-3 py-1.5 text-left transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none {suggestionIndex ===
								activeSuggestion
									? 'bg-white/[0.09]'
									: 'hover:bg-white/[0.06]'}"
								onmousedown={(event) => event.preventDefault()}
								onclick={() => chooseArtistSuggestion(suggestion)}
							>
								<ArtistIcon
									name={displayArtist}
									provider={suggestion.provider ?? (suggestion.local ? 'local' : null)}
									iconUrl={suggestion.icon_url ?? null}
									baseUrl={localBaseUrl}
									size="sm"
								/>
								<span class="min-w-0 flex-1">
									<span class="block truncate text-[13px] font-semibold text-white/90">
										{displayArtist}
									</span>
									<span
										class="mt-0.5 flex flex-wrap items-center gap-x-1.5 gap-y-0 text-[10.5px] text-white/45"
									>
										<span>{t('discovery.suggestions.artistHint')}</span>
										{#each providerNames as providerName (providerName)}
											<span aria-hidden="true">·</span>
											<span class="truncate">{providerName}</span>
										{/each}
									</span>
								</span>
								<SearchSourceBadges cached={suggestion.cached} local={suggestion.local} compact />
							</button>
						</li>
					{/each}
				{/if}
				{#if filteredQuerySuggestions.length > 0}
					<li
						class="px-3 pt-1 pb-0.5 text-[10px] font-bold tracking-[0.16em] text-white/35 uppercase {collectionSearchSuggestions.length >
							0 || remoteArtistSuggestions.length > 0
							? 'mt-1 border-t border-white/[0.06] pt-1.5'
							: ''}"
					>
						{t('discovery.suggestions.online')}
					</li>
					{#each filteredQuerySuggestions as suggestion, queryIndex (suggestion.text)}
						{const suggestionIndex = $derived(
							collectionSearchSuggestions.length + remoteArtistSuggestions.length + queryIndex
						)}
						<li
							id="master-search-suggestion-{suggestionIndex}"
							role="option"
							aria-selected={suggestionIndex === activeSuggestion}
						>
							<button
								type="button"
								class="flex w-full items-center gap-2.5 rounded-xl px-3 py-2 text-left text-[13px] text-white/85 transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none {suggestionIndex ===
								activeSuggestion
									? 'bg-white/[0.09]'
									: 'hover:bg-white/[0.06]'}"
								onmousedown={(event) => event.preventDefault()}
								onclick={() => chooseSuggestion(suggestion)}
							>
								<Search class="h-3.5 w-3.5 shrink-0 text-white/35" />
								<span class="min-w-0 flex-1 truncate">{suggestion.text}</span>
								<SearchSourceBadges cached={suggestion.cached} local={suggestion.local} compact />
							</button>
						</li>
					{/each}
				{/if}
			</ul>
		{:else if searchFocused && !query.trim() && searchHistory.length > 0}
			<ul
				class="absolute inset-x-0 top-full z-50 mt-2 overflow-hidden rounded-2xl border border-white/10 bg-[#15111f] p-1.5 shadow-[0_24px_60px_-20px_rgba(0,0,0,0.9)]"
				aria-label={t('search.recentSearches')}
			>
				<li
					class="px-3 pt-1.5 pb-1 text-[10px] font-bold tracking-[0.16em] text-white/35 uppercase"
				>
					{t('search.recentSearches')}
				</li>
				{#each searchHistory as term (term)}
					<li>
						<button
							type="button"
							class="flex w-full items-center gap-2.5 rounded-xl px-3 py-2 text-left text-sm text-white/80 transition hover:bg-white/[0.06] focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
							onmousedown={(event) => event.preventDefault()}
							onclick={() => chooseRecentSearch(term)}
						>
							<Search class="h-3.5 w-3.5 shrink-0 text-white/30" />
							<span class="truncate">{term}</span>
						</button>
					</li>
				{/each}
			</ul>
		{/if}
	</div>
{/snippet}

{#snippet skipVoteStatus(compact: boolean)}
	{#if currentSkip}
		<div
			class="flex flex-wrap items-center gap-x-2 gap-y-1 text-[10.5px] leading-relaxed {compact
				? 'mt-1.5'
				: 'mt-3'}"
		>
			<span
				class="inline-flex items-center gap-1 rounded-full border px-2 py-0.5 font-semibold {currentSkip.outcome ===
				'open'
					? 'border-fuchsia-300/25 bg-fuchsia-500/10 text-fuchsia-100'
					: currentSkip.outcome === 'passed'
						? 'border-emerald-400/25 bg-emerald-500/10 text-emerald-100'
						: currentSkip.outcome === 'rejected'
							? 'border-rose-400/25 bg-rose-500/10 text-rose-100'
							: 'border-white/10 bg-white/[0.04] text-white/55'}"
			>
				Skip vote · {skipOutcomeLabel(currentSkip.outcome)}
			</span>
			<span
				class="text-white/55 tabular-nums"
				title="Only online guests and the host are eligible to vote."
			>
				{currentSkip.yes_votes} yes · {currentSkip.no_votes} no · {currentSkip.votes_cast}/{currentSkip.eligible_voters}
				voted
			</span>
			{#if currentSkip.host_vote}
				<span class="text-white/45">
					You voted {currentSkip.host_vote === 'yes' ? 'Skip' : 'Keep'}
				</span>
			{/if}
		</div>
	{/if}
{/snippet}

{#snippet searchResultRow(item: MusicSearchResult)}
	{const identity = $derived(resultIdentity(item))}
	{const selectedSource = $derived(
		selectSourceForResult(item, selectedSourceKeys[identity] ?? null)
	)}
	{const itemState = $derived(
		deriveResultQueueState(item, selectedSource, snapshot, submittingKey)
	)}
	{const sources = $derived(resultSources(item))}
	{const merged = $derived(sources.length > 1)}
	{const itemQuality = $derived(qualityForResult(item))}
	{const qualityLoading = $derived(!itemQuality && qualityRowStatus(item) === 'loading')}
	{const sourceBadges = $derived(resultBadgeState(item, selectedSource))}
	{const artistName = $derived(cleanArtist(item.artist))}
	{const albumName = $derived(cleanText(item.album))}
	<article
		use:observeSearchQuality={item}
		class="flex items-center gap-2.5 rounded-2xl border border-white/[0.05] bg-white/[0.03] p-2 transition hover:border-white/[0.09] hover:bg-white/[0.05] sm:gap-3.5 sm:p-2.5"
	>
		<TrackThumb
			baseUrl={localBaseUrl}
			provider={selectedSource.provider}
			sourceId={selectedSource.source_id}
			label={item.title}
			class="h-12 w-12 rounded-xl text-sm sm:h-[68px] sm:w-[68px] sm:rounded-2xl sm:text-lg"
		/>
		<div class="min-w-0 flex-1">
			<div class="flex min-w-0 items-start gap-2">
				<p
					class="line-clamp-2 min-w-0 flex-1 text-[13px] leading-snug font-semibold text-white/95 sm:text-sm"
					title={item.title}
				>
					{item.title}
				</p>
				<SearchSourceBadges
					cached={sourceBadges.cached}
					local={sourceBadges.local}
					origin={sourceBadges.origin}
					compact
					class="mt-0.5"
				/>
			</div>
			<div
				class="mt-0.5 flex min-w-0 flex-wrap items-center gap-x-1.5 gap-y-0.5 text-[11px] text-white/45 sm:mt-1 sm:text-xs"
			>
				{#if artistName}
					<ArtistLink
						artist={item.artist}
						onopen={openArtist}
						class="max-w-full min-w-0 text-white/65"
					/>
					<span aria-hidden="true" class="text-white/25">·</span>
				{/if}
				<span class="shrink-0">
					{item.duration_secs != null ? formatDuration(item.duration_secs) : '—'}
				</span>
				{#if !merged}
					<span aria-hidden="true" class="text-white/25">·</span>
					<span class="shrink-0 font-semibold text-white/60">
						{providerLabel(selectedSource.provider)}
					</span>
				{/if}
				{#if albumName}
					<span aria-hidden="true" class="text-white/25">·</span>
					<span class="max-w-[16rem] min-w-0 truncate text-white/35">
						{albumName}{#if item.year != null}&nbsp;· {item.year}{/if}
					</span>
				{/if}
				<SearchQualityBadge quality={itemQuality} loading={qualityLoading} compact />
			</div>
			{#if merged}
				<div
					class="mt-1 flex flex-wrap items-center gap-1"
					role="group"
					aria-label={t('discovery.sources.select', { title: item.title })}
				>
					<span class="sr-only">{t('discovery.sources.label')}</span>
					{#each sources as source (trackKey(source.provider, source.source_id))}
						{const sourceKey = $derived(trackKey(source.provider, source.source_id))}
						{const selected = $derived(
							trackKey(selectedSource.provider, selectedSource.source_id) === sourceKey
						)}
						<button
							type="button"
							class="inline-flex h-6 items-center gap-1 rounded-full border px-2 text-[10px] font-semibold transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none {selected
								? 'border-fuchsia-300/30 bg-fuchsia-500/15 text-fuchsia-100'
								: 'border-white/[0.08] bg-white/[0.04] text-white/55 hover:border-white/20 hover:text-white'}"
							aria-pressed={selected}
							title={t('discovery.sources.use', { provider: providerLabel(source.provider) })}
							onclick={() => selectResultSource(item, source)}
						>
							{providerLabel(source.provider)}
							{#if source.cached}
								<HardDrive class="h-2.5 w-2.5" aria-hidden="true" />
							{/if}
						</button>
					{/each}
				</div>
			{/if}
		</div>
		<button
			type="button"
			class={buttonClass(itemState === 'idle' ? 'primary' : 'success', 'sm', 'min-w-[72px]')}
			disabled={submittingKey != null || itemState !== 'idle'}
			onclick={() => void addTrack(item, selectedSource)}
			aria-label={queueStateAria(item.title, itemState)}
			title={itemState === 'playing'
				? t('queue.playingTitle')
				: itemState === 'queued'
					? t('queue.alreadyQueuedTitle')
					: itemState === 'submitting'
						? t('queue.adding')
						: t('queue.addToQueueTitle')}
		>
			{#if itemState === 'submitting'}
				<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
			{:else if itemState === 'playing'}
				<Play class="h-3.5 w-3.5 fill-current" />
			{:else if itemState === 'queued'}
				<Check class="h-3.5 w-3.5" />
			{:else}
				<Plus class="h-3.5 w-3.5" />
			{/if}
			{queueStateLabel(itemState)}
		</button>
	</article>
{/snippet}

<div
	inert={notificationCenterOpen}
	class="fixed inset-0 flex flex-col overflow-hidden"
	style="padding-top: env(safe-area-inset-top);"
>
	<div class="flex min-h-0 min-w-0 flex-1 flex-col">
		<p class="sr-only" aria-live="polite">{liveMessage}</p>

		<!-- Top persistent bar: single compact row on mobile, rich bar on desktop -->
		<header
			inert={expandedOpen || mobileQueueOpen || collectionFoldersOpen}
			class="relative z-30 flex h-[52px] shrink-0 items-center gap-2 border-b border-white/[0.07] bg-[#0a0812] px-3 lg:h-16 lg:gap-3 lg:px-4"
		>
			<div
				class="flex min-w-0 flex-1 items-center gap-2 lg:w-[212px] lg:flex-none lg:shrink-0 lg:gap-3"
			>
				<div
					class="brand-mark h-9 w-9 overflow-hidden rounded-xl lg:h-11 lg:w-11 lg:rounded-2xl"
					style="background-image: none; box-shadow: none;"
				>
					<img src={appLogoUrl} alt="" class="h-full w-full object-cover" aria-hidden="true" />
				</div>
				<span
					class="inline-flex h-6 w-4 shrink-0 items-center justify-center lg:hidden"
					role="img"
					aria-label={liveStatusLabel}
					title={liveStatusLabel}
				>
					<span class="h-2 w-2 rounded-full {liveStatusDotClass}"></span>
				</span>
				<div class="min-w-0 flex-1 leading-tight">
					<p
						class="hidden truncate text-[10px] font-bold tracking-[0.2em] whitespace-nowrap text-white/40 uppercase sm:block"
						title="Good music, fair turns"
					>
						Good music, fair turns
					</p>
					<h1
						class="truncate text-[14px] font-extrabold tracking-tight text-white lg:mt-0.5 lg:text-[15px]"
						title={partyName}
					>
						{#if snapshot}
							{partyName}
						{:else}
							<span class="skeleton inline-block h-4 w-28 rounded-full align-middle"></span>
						{/if}
					</h1>
				</div>
			</div>

			{#if isDesktop}
				<!-- Desktop header search with live suggestions and local history -->
				<div class="flex min-w-0 flex-1 justify-center px-2">
					{@render searchField(false)}
				</div>
			{/if}

			<!-- Compact status pills + mobile queue/history trigger -->
			<div class="flex shrink-0 items-center gap-1.5 lg:gap-2">
				{#if runtime}
					{#if liveState === 'live'}
						<span
							class="hidden h-8 items-center gap-2 rounded-full border border-emerald-400/25 bg-emerald-500/10 px-3 text-xs font-semibold text-emerald-100 lg:inline-flex"
							title="The party is live"
						>
							<span class="live-dot h-1.5 w-1.5 rounded-full bg-emerald-400"></span>
							Live
						</span>
					{:else if liveState === 'starting'}
						<span
							class="hidden h-8 items-center gap-2 rounded-full border border-amber-300/25 bg-amber-400/10 px-3 text-xs font-semibold text-amber-100 lg:inline-flex"
							title="Opening the guest server"
						>
							<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
							Starting…
						</span>
					{:else}
						<span
							class="hidden h-8 items-center gap-2 rounded-full border border-white/[0.08] bg-white/[0.04] px-3 text-xs font-semibold text-white/55 lg:inline-flex"
							title="The party is stopped"
						>
							<span class="h-1.5 w-1.5 rounded-full bg-white/30"></span>
							Offline
						</span>
					{/if}

					{#if runtime.tunnel.active}
						<span
							class="hidden h-8 items-center gap-2 rounded-full border border-sky-400/25 bg-sky-500/10 px-3 text-xs font-semibold text-sky-100 lg:inline-flex"
							title="Reachable from the Internet — OpenTunnel active"
						>
							<Globe class="h-3.5 w-3.5" />
							Internet
						</span>
					{:else}
						<span
							class="hidden h-8 items-center gap-2 rounded-full border border-white/[0.08] bg-white/[0.04] px-3 text-xs font-semibold text-white/55 lg:inline-flex"
							title="Guests on this Wi-Fi can join"
						>
							<Wifi class="h-3.5 w-3.5" />
							Local
						</span>
					{/if}
				{:else if !booted}
					<span class="skeleton hidden h-8 w-16 rounded-full lg:inline-block"></span>
					<span class="skeleton hidden h-8 w-24 rounded-full lg:inline-block"></span>
				{:else}
					<span
						class="hidden h-8 items-center gap-2 rounded-full border border-white/[0.08] bg-white/[0.04] px-3 text-xs font-semibold text-white/55 lg:inline-flex"
					>
						<span class="h-1.5 w-1.5 rounded-full bg-white/30"></span>
						Offline
					</span>
					<span
						class="hidden h-8 items-center gap-2 rounded-full border border-white/[0.08] bg-white/[0.04] px-3 text-xs font-semibold text-white/55 lg:inline-flex"
					>
						<Wifi class="h-3.5 w-3.5" />
						Local
					</span>
				{/if}
				<button
					bind:this={notificationBellEl}
					type="button"
					class="relative inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-full border border-white/10 bg-white/[0.04] text-white/80 transition hover:border-white/20 hover:bg-white/[0.09] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none lg:h-10 lg:w-10"
					onpointerenter={loadNotificationCenter}
					onfocus={loadNotificationCenter}
					onclick={openNotificationCenter}
					aria-label={notificationBellLabel}
					aria-haspopup="dialog"
					aria-expanded={notificationCenterOpen}
					aria-controls="notification-center"
					title={notificationBellTitle}
				>
					<Bell class="h-4 w-4" />
					{#if notificationUnreadCount > 0}
						<span
							class="absolute -top-1 -right-1 inline-flex h-[18px] min-w-[18px] items-center justify-center rounded-full border border-[#0a0812] bg-fuchsia-500 px-1 text-[9.5px] leading-none font-bold text-white tabular-nums shadow-[0_4px_12px_-4px_rgba(217,70,239,0.9)]"
							aria-hidden="true"
						>
							{notificationUnreadCount > 99 ? '99+' : notificationUnreadCount}
						</span>
					{/if}
				</button>
				<button
					type="button"
					class="inline-flex h-9 shrink-0 items-center gap-1.5 rounded-full border border-white/10 bg-white/[0.04] px-2.5 text-[11px] font-semibold text-white/80 transition hover:bg-white/[0.09] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none lg:hidden"
					onclick={openMobileQueue}
					aria-label="Open up next, {pendingProposals.length} queued"
					aria-controls="queue-panel"
					aria-expanded={mobileQueueOpen}
					title="Up next queue"
				>
					<ListMusic class="h-4 w-4 shrink-0" />
					<span class="whitespace-nowrap">Up next</span>
					<span
						class="inline-flex h-5 min-w-5 items-center justify-center rounded-full px-1.5 text-[10px] font-bold tabular-nums {pendingProposals.length >
						0
							? 'bg-fuchsia-500 text-white'
							: 'bg-white/[0.08] text-white/50'}"
					>
						{pendingProposals.length > 99 ? '99+' : pendingProposals.length}
					</span>
				</button>
			</div>
		</header>

		<CollectionActivityBar
			activity={collectionActivity}
			onopen={() => openCollectionFoldersDialog()}
			onpause={() => void pauseTagReadingAction()}
			onresume={() => void resumeTagReadingAction()}
			onstop={() => void stopTagReadingAction()}
			onstopbackground={() => void stopBackgroundAnalysisAction()}
			tagReadingPaused={tagReadingState === 'paused'}
			tagReadingStopped={tagReadingState === 'stopped'}
			{tagReadingBusy}
			backgroundBusy={backgroundAnalysisStopBusy}
		/>

		{#if updateBannerVisible && updateStatus}
			<UpdateBanner
				status={updateStatus}
				busy={updateInstalling}
				progress={updateProgressPercent}
				progressLabel={updateProgressLabel}
				oninstall={() => void installUpdate()}
				ondownload={() => void openStoredUpdateUrl(updateStatus?.download_url)}
				onrelease={() => void openStoredUpdateUrl(updateStatus?.release_url)}
				ondismiss={dismissUpdateBanner}
			/>
		{/if}

		<SupportPrompt
			state={supportPromptState}
			eligible={Boolean(supportPromptState?.eligible)}
			suppressed={supportPromptSuppressed}
			busy={supportPromptBusy}
			openSupport={openSupportWorkspace}
			onSnooze={() => void snoozeSupportPromptAction()}
			onOptOut={() => void optOutSupportPromptAction()}
			onDismiss={dismissSupportPromptForSession}
		/>

		<div class="flex min-h-0 flex-1">
			<!-- Left sidebar: desktop navigation + sticky-bottom Invite card -->
			<aside
				inert={expandedOpen || mobileQueueOpen || collectionFoldersOpen}
				class="hidden w-[228px] shrink-0 flex-col overflow-hidden border-r border-white/[0.07] bg-[#0a0812]/60 lg:flex"
			>
				<nav class="min-h-0 flex-1 overflow-y-auto p-3" aria-label="Workspaces">
					<p class="{EYEBROW} px-3 pt-2 pb-2">Workspace</p>
					<ul class="space-y-1">
						{#each NAV_ITEMS as item (item.id)}
							{const Icon = $derived(item.icon)}
							<li>
								<button
									type="button"
									class="group flex min-h-11 w-full items-center gap-3 rounded-xl px-2.5 py-2 text-left text-sm font-semibold transition duration-150 focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none {workspace ===
									item.id
										? 'bg-white/[0.08] text-white ring-1 ring-white/10'
										: 'text-white/60 hover:bg-white/[0.05] hover:text-white'}"
									aria-current={workspace === item.id ? 'page' : undefined}
									onpointerenter={() => prefetchWorkspace(item.id)}
									onfocus={() => prefetchWorkspace(item.id)}
									onclick={() => selectWorkspace(item.id)}
								>
									<span
										class="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg transition {workspace ===
										item.id
											? 'bg-accent-gradient text-white shadow-[0_8px_20px_-10px_rgba(217,70,239,0.8)]'
											: 'bg-white/[0.05] text-white/55 group-hover:text-white'}"
									>
										<Icon class="h-4 w-4" />
									</span>
									<span class="min-w-0 flex-1 truncate">{item.label}</span>
									{#if item.id === 'salon' && pendingJoins.length > 0}
										<span
											class="inline-flex h-5 min-w-5 items-center justify-center rounded-full bg-amber-400/20 px-1.5 text-[10px] font-bold text-amber-100 tabular-nums"
											title="{pendingJoins.length} pending join {pendingJoins.length === 1
												? 'request'
												: 'requests'}"
										>
											{pendingJoins.length}
										</span>
									{/if}
									{#if item.id === 'salon' && onlineCount > 0}
										<span
											class="inline-flex items-center gap-1 rounded-full bg-emerald-500/10 px-1.5 py-0.5 text-[10px] font-bold text-emerald-200 tabular-nums"
											title="{onlineCount} online"
										>
											<span class="h-1.5 w-1.5 rounded-full bg-emerald-400"></span>
											{onlineCount}
										</span>
									{/if}
									{#if item.id === 'history' && deduplicatedHistory.length > 0}
										<span
											class="inline-flex h-5 min-w-5 items-center justify-center rounded-full bg-white/[0.06] px-1.5 text-[10px] font-bold text-white/50 tabular-nums"
											title="{deduplicatedHistory.length} unique tracks in history"
										>
											{deduplicatedHistory.length > 999 ? '999+' : deduplicatedHistory.length}
										</span>
									{/if}
								</button>
							</li>
						{/each}
					</ul>
				</nav>

				{#if booted}
					{#if runtime?.preferred_port_fallback}
						<div
							class="mx-3 mb-2 shrink-0 rounded-xl border border-amber-400/25 bg-amber-400/10 px-3 py-2 text-[10.5px] leading-relaxed text-amber-100/90"
							role="status"
						>
							Preferred port unavailable — reshare the new invite QR/link.
						</div>
					{/if}
					<InviteCard
						active={Boolean(guestInfo)}
						opening={Boolean(partyActive && !guestInfo)}
						qrSvg={displayedQrSvg}
						usingPublic={usingPublicInvite}
						publicAvailable={Boolean(publicUrl)}
						onshare={() => void shareInviteAction()}
						ontoggle={() => (showLanInvite = !showLanInvite)}
					/>
				{/if}
			</aside>

			<!-- Main column: workspace content + sticky bottom Now Playing -->
			<main
				bind:this={mainEl}
				inert={expandedOpen || mobileQueueOpen || collectionFoldersOpen}
				class="min-h-0 min-w-0 flex-1 overflow-y-auto overscroll-contain"
				onscroll={handleMainScroll}
			>
				{#if !booted}
					<div class="space-y-5 p-4 sm:p-5 lg:p-7" aria-busy="true" aria-label="Loading party">
						<div class="skeleton h-[380px] rounded-[28px]"></div>
						<div class="grid grid-cols-2 gap-5">
							<div class="skeleton h-36 rounded-[28px]"></div>
							<div class="skeleton h-36 rounded-[28px]"></div>
						</div>
					</div>
				{:else if bootError && !snapshot}
					<div class="flex h-full items-center justify-center p-6">
						<div class="panel w-full max-w-lg rounded-[32px] p-8 text-center sm:p-10">
							<div
								class="mx-auto flex h-14 w-14 items-center justify-center rounded-2xl border border-rose-400/20 bg-rose-500/10 text-rose-200"
							>
								<PlugZap class="h-6 w-6" />
							</div>
							<h2 class="mt-5 text-2xl font-extrabold tracking-tight text-white">
								The party service isn't answering
							</h2>
							<p class="mx-auto mt-2 max-w-sm text-sm leading-relaxed text-white/55">
								Party Player couldn't reach its local service. Give it a second and try again.
							</p>
							{#if bootError}
								<p class="mt-3 text-xs text-rose-100/70">{bootError}</p>
							{/if}
							<button
								type="button"
								class={buttonClass('primary', 'lg', 'mt-6')}
								onclick={() => void connect()}
								disabled={booting}
							>
								{#if booting}
									<LoaderCircle class="h-4 w-4 animate-spin" />
								{:else}
									<RefreshCw class="h-4 w-4" />
								{/if}
								Try again
							</button>
						</div>
					</div>
				{:else}
					<div class="flex min-h-full flex-col">
						<div class="min-w-0 flex-1 pb-2">
							{#if workspace === 'search'}
								<!-- ========================== SEARCH ========================== -->
								<div class="mx-auto w-full max-w-[940px] lg:p-7">
									{#if !isDesktop}
										<div
											class="sticky top-0 z-30 border-b border-white/[0.07] bg-[#0b0912]/95 px-3 py-2"
										>
											{@render searchField(true)}
										</div>
									{/if}
									<div class="px-3 pt-3 pb-4 sm:p-5 lg:p-0">
										<header
											class="flex flex-wrap items-center justify-between gap-2 sm:items-end sm:gap-3"
										>
											<div class="min-w-0">
												<p class={EYEBROW}>{t('search.eyebrow')}</p>
												<h2
													class="mt-0.5 text-xl font-extrabold tracking-tight text-white sm:mt-1 sm:text-2xl"
												>
													{t('search.title')}
												</h2>
												{#if submittedQuery}
													<p class="mt-1 truncate text-xs text-white/50 sm:text-sm">
														{t('search.resultsFor')}
														<span class="font-semibold text-white/85">“{submittedQuery}”</span>
													</p>
												{/if}
											</div>
											{#if submittedQuery}
												<div
													class="flex w-full max-w-full items-center gap-1 overflow-x-auto rounded-full border border-white/[0.07] bg-black/25 p-1 sm:w-auto"
													role="group"
													aria-label={t('search.filterProviderGroup')}
												>
													{#each PROVIDERS as provider (provider.value)}
														{const count = $derived(
															provider.value === 'all'
																? durationFilteredResults.length
																: durationFilteredResults.filter((item) =>
																		resultMatchesProvider(item, provider.value)
																	).length
														)}
														{const providerUnavailable = $derived(
															(provider.value === 'youtube' && youtubeUnavailable) ||
																(provider.value === 'soundcloud' && soundcloudUnavailable)
														)}
														<button
															type="button"
															class="inline-flex h-7 items-center gap-1.5 rounded-full px-2.5 text-[11px] font-semibold transition duration-150 focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none sm:h-8 sm:px-3 sm:text-xs {providerUnavailable
																? 'cursor-not-allowed text-white/30'
																: providerFilter === provider.value
																	? 'bg-accent-gradient text-white shadow-[0_8px_20px_-10px_rgba(217,70,239,0.8)]'
																	: 'text-white/55 hover:bg-white/[0.06] hover:text-white'}"
															aria-pressed={providerFilter === provider.value &&
																!providerUnavailable}
															aria-label={providerUnavailable
																? t('search.providerUnavailable', { provider: provider.label })
																: undefined}
															disabled={providerUnavailable}
															title={providerUnavailable
																? t('search.providerUnavailableTitle', {
																		provider: provider.label
																	})
																: t('search.showProviderResults', {
																		provider: provider.label
																	})}
															onclick={() => selectProviderFilter(provider.value)}
														>
															{provider.label}
															{#if providerUnavailable}
																<span
																	class="text-[9px] font-bold tracking-wide uppercase opacity-75"
																>
																	{t('search.unavailable')}
																</span>
															{:else}
																<span class="font-mono text-[10px] tabular-nums opacity-70">
																	{count}
																</span>
															{/if}
														</button>
													{/each}
												</div>
											{/if}
										</header>

										<p class="sr-only" role="status" aria-live="polite">{searchLiveMessage}</p>
										<p class="sr-only" role="status" aria-live="polite">
											{artistFilterLiveMessage}
										</p>
										<p class="sr-only" role="status" aria-live="polite">
											{qualityLiveMessage}
										</p>

										<section
											aria-labelledby={followedArtists.length > 0
												? 'followed-artists-title'
												: 'followed-artists-empty-title'}
											aria-busy={followedArtistsLoading || followedArtistsRefreshing}
											class="mt-2.5 rounded-2xl border border-white/[0.07] bg-white/[0.025] {followedArtists.length >
											0
												? 'px-3 py-2'
												: 'px-3 py-1.5'}"
										>
											{#if followedArtists.length > 0}
												<div class="flex flex-wrap items-center justify-between gap-2">
													<div class="flex min-w-0 items-center gap-2">
														<span
															class="flex h-6 w-6 shrink-0 items-center justify-center rounded-lg border border-amber-300/20 bg-amber-400/10 text-amber-200"
														>
															<Star class="h-3 w-3" aria-hidden="true" />
														</span>
														<h3
															id="followed-artists-title"
															class="flex items-center gap-1.5 text-[12px] font-extrabold tracking-tight text-white"
														>
															{t('artists.followedTitle')}
															<span
																class="inline-flex h-5 min-w-5 items-center justify-center rounded-full border border-white/[0.08] bg-white/[0.05] px-1.5 font-mono text-[10px] font-semibold text-white/60 tabular-nums"
															>
																{followedArtists.length}
															</span>
														</h3>
													</div>
													<button
														type="button"
														class={buttonClass('secondary', 'xs')}
														onclick={() => void refreshFollowedArtistsAction()}
														disabled={followedArtistsRefreshing || followedArtistsLoading}
														aria-label={t('artists.refreshAria')}
														title={t('artists.refreshTitle')}
													>
														{#if followedArtistsRefreshing}
															<LoaderCircle class="h-3 w-3 animate-spin" aria-hidden="true" />
														{:else}
															<RefreshCw class="h-3 w-3" aria-hidden="true" />
														{/if}
														{followedArtistsRefreshing
															? t('artists.refreshing')
															: t('artists.refresh')}
													</button>
												</div>

												{#if followedArtistsError}
													<p
														role="alert"
														class="mt-1.5 rounded-xl border border-rose-400/20 bg-rose-500/10 px-2.5 py-1 text-[10.5px] leading-relaxed text-rose-100/80"
													>
														{t('artists.errorStatus', { error: followedArtistsError })}
													</p>
												{/if}

												<ul
													class="mt-1.5 max-h-36 space-y-1 overflow-y-auto overscroll-contain pr-0.5"
												>
													{#each followedArtists as artist (artist.name.toLowerCase())}
														{const busy = $derived(
															followedArtistBusy === artist.name.trim().toLowerCase()
														)}
														{const refreshedDate = $derived(
															formatSupportDate(artist.last_refreshed_secs)
														)}
														<li
															class="flex items-center gap-2 rounded-xl border border-white/[0.05] bg-black/20 p-1.5"
														>
															<button
																type="button"
																class="flex min-w-0 flex-1 items-center gap-2 rounded-lg text-left focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
																onclick={() => openArtist(artist.name)}
																aria-label={t('artists.openArtist', {
																	artist: artist.name
																})}
																title={t('artists.openArtistTitle', {
																	artist: artist.name
																})}
															>
																<ArtistIcon
																	name={artist.name}
																	provider={artist.provider}
																	baseUrl={localBaseUrl}
																	size="sm"
																/>
																<span class="min-w-0 flex-1">
																	<span class="block truncate text-xs font-semibold text-white/90">
																		{artist.name}
																	</span>
																	<span
																		class="mt-0.5 flex flex-wrap items-center gap-x-1.5 gap-y-0.5 text-[10px] text-white/45"
																	>
																		<span>
																			{artist.tracks.length === 1
																				? t('artists.trackCountOne')
																				: t('artists.trackCount', {
																						count: artist.tracks.length
																					})}
																		</span>
																		<span aria-hidden="true">·</span>
																		<span>
																			{#if refreshedDate}
																				{t('artists.lastRefreshed', {
																					date: refreshedDate
																				})}
																			{:else}
																				{t('artists.neverRefreshed')}
																			{/if}
																		</span>
																	</span>
																	{#if artist.last_error}
																		<span
																			class="mt-0.5 block truncate text-[10px] text-rose-200/80"
																			title={artist.last_error}
																		>
																			{t('artists.lastError', {
																				error: artist.last_error
																			})}
																		</span>
																	{/if}
																</span>
															</button>
															<button
																type="button"
																class="flex h-7 w-7 shrink-0 items-center justify-center rounded-full border border-white/[0.08] bg-white/[0.03] text-amber-200/80 transition hover:border-rose-400/30 hover:bg-rose-500/10 hover:text-rose-100 focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-50"
																onclick={() => toggleArtistFollow(artist.name, artist.provider)}
																disabled={followedArtistBusy !== null}
																aria-label={t('artists.unfollowAria', {
																	artist: artist.name
																})}
																title={t('artists.unfollow')}
															>
																{#if busy}
																	<LoaderCircle
																		class="h-3.5 w-3.5 animate-spin"
																		aria-hidden="true"
																	/>
																{:else}
																	<Star class="h-3.5 w-3.5 fill-current" aria-hidden="true" />
																{/if}
															</button>
														</li>
													{/each}
												</ul>
											{:else}
												<div class="flex items-center gap-2">
													<Star class="h-3.5 w-3.5 shrink-0 text-amber-200/80" aria-hidden="true" />
													<h3 id="followed-artists-empty-title" class="sr-only">
														{t('artists.followedTitle')}
													</h3>
													<p class="min-w-0 flex-1 text-[11px] leading-snug text-white/45">
														{#if followedArtistsLoading}
															<span class="inline-flex items-center gap-1.5">
																<LoaderCircle class="h-3 w-3 animate-spin" aria-hidden="true" />
																{t('artists.loading')}
															</span>
														{:else if followedArtistsError}
															<span role="alert" class="text-rose-100/80">
																{t('artists.errorStatus', { error: followedArtistsError })}
															</span>
														{:else}
															{t('artists.emptyHintCompact')}
														{/if}
													</p>
												</div>
											{/if}
										</section>

										{#if artistFilter}
											<div
												class="mt-3 flex flex-wrap items-center gap-2 rounded-2xl border border-fuchsia-300/15 bg-fuchsia-500/[0.06] px-2.5 py-2 sm:px-3"
												role="group"
												aria-label={t('search.artistFilterGroup')}
											>
												<SearchArtistChip
													artist={artistFilter}
													provider={artistChipProvider}
													iconUrl={artistChipIconUrl}
													baseUrl={localBaseUrl}
													onremove={removeArtistFilter}
												/>
												<span class="min-w-0 flex-1 text-[11px] text-white/45">
													{t('search.artistFilterHint')}
												</span>
												{#if !showArtistResultsHeader}
													{@render artistFollowToggle(artistFilter, artistChipProvider, true)}
												{/if}
											</div>
										{/if}

										{#if showArtistResultsHeader && submittedArtist}
											<div
												class="mt-3 flex flex-wrap items-center gap-2.5 rounded-2xl border border-fuchsia-300/15 bg-fuchsia-500/[0.05] px-3 py-2"
											>
												<ArtistIcon
													name={submittedArtist}
													provider={artistChipProvider}
													iconUrl={artistChipIconUrl}
													baseUrl={localBaseUrl}
													size="sm"
												/>
												<div class="min-w-0 flex-1">
													<p
														class="text-[9.5px] font-bold tracking-[0.16em] text-fuchsia-200/80 uppercase"
													>
														{t('search.artistResultsEyebrow')}
													</p>
													<p class="truncate text-sm font-extrabold tracking-tight text-white">
														{t('search.artistResultsTitle', { artist: submittedArtist })}
													</p>
												</div>
												{#if searching && results.length === 0}
													<span
														class="inline-flex max-w-full min-w-0 items-center gap-1.5 text-[11px] text-white/55"
													>
														<LoaderCircle class="h-3.5 w-3.5 shrink-0 animate-spin" />
														<span class="truncate">
															{t('search.artistResultsLoading', {
																artist: submittedArtist
															})}
														</span>
													</span>
												{:else}
													<span
														class="inline-flex h-6 shrink-0 items-center rounded-full border border-white/[0.08] bg-black/20 px-2 font-mono text-[10px] font-semibold text-white/65 tabular-nums"
													>
														{filteredResults.length === 1
															? t('search.artistResultsCountOne')
															: t('search.artistResultsCount', {
																	count: filteredResults.length
																})}
													</span>
												{/if}
												{@render artistFollowToggle(submittedArtist, artistChipProvider, true)}
											</div>
										{/if}

										{#if submittedMediaUrl}
											<div
												class="mt-3 flex flex-wrap items-center justify-between gap-2 rounded-2xl border border-fuchsia-300/15 bg-fuchsia-500/[0.06] px-3 py-2 text-xs"
												role="status"
											>
												<div class="min-w-0 flex-1">
													<p class="font-semibold text-fuchsia-100">
														{t('search.resolvedFromUrl')}
													</p>
													<p class="mt-0.5 break-all text-white/50">{submittedMediaUrl}</p>
												</div>
												<div class="flex shrink-0 flex-wrap items-center gap-1.5">
													<button
														type="button"
														class={buttonClass('secondary', 'xs')}
														onclick={() => void openResolvedMediaUrlAction(submittedMediaUrl)}
													>
														<ExternalLink class="h-3 w-3" />
														{t('search.openExternally')}
													</button>
													<button
														type="button"
														class={buttonClass('secondary', 'xs')}
														onclick={() => {
															if (results[0]) query = results[0].title;
															submittedQuery = '';
															results = [];
															searched = false;
															searchError = null;
															void focusSearch();
														}}
													>
														{t('search.editSearch')}
													</button>
												</div>
											</div>
										{/if}

										{#if searchRefreshedNotice}
											<div
												class="mt-3 flex items-start gap-2 rounded-2xl border border-sky-400/20 bg-sky-500/[0.08] px-3 py-2.5 text-xs leading-relaxed text-sky-50"
												role="status"
												aria-live="polite"
											>
												<RefreshCw class="mt-0.5 h-3.5 w-3.5 shrink-0" aria-hidden="true" />
												<div class="min-w-0 flex-1">
													<p class="font-semibold">{t('search.resultsRefreshed')}</p>
													<p class="mt-0.5 text-sky-100/75">
														{t('search.resultsRefreshedDetail')}
													</p>
												</div>
												<button
													type="button"
													class="flex h-7 w-7 shrink-0 items-center justify-center rounded-full text-sky-100/70 transition hover:bg-sky-500/20 hover:text-white focus-visible:ring-2 focus-visible:ring-sky-300 focus-visible:outline-none"
													onclick={() => (searchRefreshedNotice = false)}
													aria-label={t('search.dismissNotice')}
													title={t('search.dismissNotice')}
												>
													<X class="h-3.5 w-3.5" />
												</button>
											</div>
										{/if}

										{#if providerBannerVisible}
											<div
												role="status"
												aria-live="polite"
												class="mt-3 flex flex-wrap items-center gap-2 rounded-2xl border border-amber-300/25 bg-amber-400/[0.08] px-3 py-2.5 text-xs leading-relaxed text-amber-50 sm:mt-4 sm:px-4"
											>
												<TriangleExclamationPoint class="h-4 w-4 shrink-0 text-amber-200" />
												<p
													class="min-w-[12rem] flex-1"
													title={providerHealth?.youtube.reason ?? undefined}
												>
													{providerBannerMessage}
												</p>
												<button
													type="button"
													class={buttonClass('secondary', 'xs')}
													onclick={() => void checkProviderHealthNow()}
													disabled={providerHealthCheckBusy}
													title="Check provider availability now"
												>
													{#if providerHealthCheckBusy}
														<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
													{:else}
														<RefreshCw class="h-3.5 w-3.5" />
													{/if}
													{providerHealthCheckBusy ? 'Checking…' : 'Check now'}
												</button>
												<button
													type="button"
													class="flex h-7 w-7 shrink-0 items-center justify-center rounded-full text-amber-100/70 transition hover:bg-amber-400/15 hover:text-white focus-visible:ring-2 focus-visible:ring-amber-300 focus-visible:outline-none"
													onclick={() => (providerHealthDismissed = true)}
													aria-label="Dismiss provider availability notice"
													title="Dismiss"
												>
													<X class="h-3.5 w-3.5" />
												</button>
											</div>
										{/if}

										<div class="mt-3 sm:mt-5">
											{#if searchError && results.length === 0}
												<div
													class="rounded-2xl border border-rose-400/20 bg-rose-500/[0.08] px-3 py-3 text-sm leading-relaxed text-rose-100/85 sm:px-4 sm:py-3.5"
												>
													<p class="font-semibold">{t('search.searchFailed')}</p>
													<p class="mt-1 text-xs leading-relaxed text-rose-100/75">{searchError}</p>
													<button
														type="button"
														class={buttonClass('secondary', 'sm', 'mt-3')}
														disabled={searching || urlResolving}
														onclick={() =>
															submittedMediaUrl
																? void resolveSearchUrl(submittedMediaUrl)
																: void runSearch(submittedQuery)}
													>
														{#if searching}
															<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
														{:else}
															<RefreshCw class="h-3.5 w-3.5" />
														{/if}
														{t('search.tryAgain')}
													</button>
												</div>
											{:else if (searching || urlResolving) && results.length === 0}
												<div
													class="space-y-2 sm:space-y-2.5"
													aria-label={t('search.searchingAria')}
												>
													{#each [0, 1, 2, 3, 4] as index (index)}
														<div
															class="flex items-center gap-2.5 rounded-2xl border border-white/[0.05] bg-white/[0.025] p-2 sm:gap-3.5 sm:p-2.5"
														>
															<div
																class="skeleton h-12 w-12 shrink-0 rounded-xl sm:h-[68px] sm:w-[68px] sm:rounded-2xl"
															></div>
															<div class="min-w-0 flex-1 space-y-2">
																<div class="skeleton h-4 w-3/4 rounded-full"></div>
																<div class="skeleton h-3 w-1/2 rounded-full"></div>
															</div>
															<div
																class="skeleton h-8 w-14 shrink-0 rounded-full sm:h-9 sm:w-16"
															></div>
														</div>
													{/each}
												</div>
											{:else if !submittedQuery && !searched}
												<div
													class="flex flex-col items-center justify-center rounded-2xl border border-dashed border-white/10 px-3 py-8 text-center sm:px-4 sm:py-12"
												>
													<span
														class="flex h-11 w-11 items-center justify-center rounded-2xl bg-white/[0.05] text-fuchsia-200 sm:h-12 sm:w-12"
													>
														<Search class="h-5 w-5" />
													</span>
													<h3
														class="mt-2.5 text-[15px] font-bold tracking-tight text-white sm:mt-3 sm:text-base"
													>
														{t('search.findTitle')}
													</h3>
													<p class="mt-1 max-w-sm text-xs leading-relaxed text-white/45">
														{t('search.findDetail')}
													</p>
													<button
														type="button"
														class={buttonClass('primary', 'md', 'mt-3 sm:mt-4')}
														onclick={focusSearch}
													>
														<Search class="h-4 w-4" />
														{t('search.searchTrack')}
													</button>
												</div>
											{:else if results.length === 0}
												{#if searched}
													<div
														class="rounded-2xl border border-dashed border-white/10 px-3 py-7 text-center sm:px-4 sm:py-10"
													>
														<p class="text-sm font-semibold text-white/75">
															{t('search.noResults')}
														</p>
														<p class="mt-1 text-xs text-white/40">
															{#if artistFilter}
																{t('search.artistResultsEmpty', { artist: artistFilter })}
															{:else}
																{t('search.noResultsDetail', { query: submittedQuery })}
															{/if}
														</p>
														<button
															type="button"
															class={buttonClass('secondary', 'sm', 'mt-3 sm:mt-4')}
															onclick={focusSearch}
														>
															<Search class="h-3.5 w-3.5" />
															{t('search.editSearch')}
														</button>
													</div>
												{/if}
											{:else}
												{#if filteredResults.length === 0}
													<div
														class="rounded-2xl border border-dashed border-white/10 px-3 py-6 text-center sm:px-4 sm:py-8"
													>
														{#if searchDurationFilterEnabled && durationFilteredResults.length === 0 && results.length > 0}
															<p class="text-sm font-semibold text-white/75">
																{t('search.noDurationResults', {
																	minutes: normalizedSearchDurationMinutes
																})}
															</p>
															<p class="mt-1 text-xs text-white/40">
																{t('search.durationHidden', {
																	count: durationHiddenResultCount,
																	s: durationHiddenResultCount === 1 ? '' : 's',
																	minutes: normalizedSearchDurationMinutes
																})}
																{hasMoreResults
																	? t('search.loadMoreOrRaise')
																	: t('search.raiseOrDisable')}
															</p>
														{:else}
															<p class="text-sm font-semibold text-white/75">
																{t('search.noProviderResults', {
																	provider: selectedProviderLabel
																})}
															</p>
															<p class="mt-1 text-xs text-white/40">
																{hasMoreResults
																	? t('search.tryFilterOrLoadMore')
																	: t('search.tryAnotherFilter')}
															</p>
														{/if}
													</div>
												{:else}
													<div class="space-y-2">
														{#each groupedResultRows as row (row.key)}
															{#if row.kind === 'album'}
																{const collapsed = $derived(collapsedAlbumKeys.has(row.key))}
																<section
																	class="rounded-[22px] border border-white/[0.07] bg-white/[0.02] p-1.5 sm:p-2"
																	aria-label={t('discovery.albumSection', {
																		album: row.album
																	})}
																>
																	<SearchAlbumHeading
																		album={row.album}
																		artist={row.artist}
																		trackCount={row.items.length}
																		year={row.year}
																		baseUrl={localBaseUrl}
																		provider={row.items[0]?.provider ?? null}
																		sourceId={row.items[0]?.source_id ?? null}
																		bodyId={albumBodyId(row.key)}
																		expanded={!collapsed}
																		ontoggle={() => toggleAlbumRow(row.key)}
																		onopenartist={openArtist}
																		cached={Boolean(row.items[0]?.cached)}
																		local={Boolean(
																			row.items[0]?.local || row.items[0]?.origin === 'folder'
																		)}
																		origin={row.items[0]?.origin ?? null}
																	/>
																	{#if !collapsed}
																		<div
																			id={albumBodyId(row.key)}
																			class="mt-1.5 space-y-1.5 sm:mt-2"
																		>
																			{#each row.items as item (resultIdentity(item))}
																				{@render searchResultRow(item)}
																			{/each}
																		</div>
																	{/if}
																</section>
															{:else}
																{@render searchResultRow(row.item)}
															{/if}
														{/each}
													</div>
												{/if}
											{/if}

											{#if hasMoreResults}
												<div class="mt-3 flex flex-col items-center gap-2 sm:mt-4">
													{#if loadMoreError}
														<p
															class="text-center text-xs leading-relaxed text-rose-100/80"
															role="alert"
														>
															{t('search.loadMoreError', { error: loadMoreError })}
														</p>
													{:else if searchLoadMorePaused}
														<p class="text-center text-xs leading-relaxed text-white/45">
															{t('search.moreAvailable')}
														</p>
													{/if}
													<button
														type="button"
														class={buttonClass('secondary', 'sm')}
														disabled={loadingMore || searching}
														onclick={() => void loadMore()}
														aria-busy={loadingMore}
														aria-label={loadMoreError ? t('search.tryAgain') : t('search.loadMore')}
													>
														{#if loadingMore}
															<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
														{/if}
														{loadingMore
															? t('search.loadingMoreButton')
															: loadMoreError
																? t('search.tryAgain')
																: t('search.loadMore')}
													</button>
													<span class="sr-only" role="status" aria-live="polite">
														{loadingMore ? t('search.loadingMoreStatus') : ''}
													</span>
													<div
														bind:this={searchSentinelEl}
														class="h-px w-full"
														aria-hidden="true"
													></div>
												</div>
											{/if}
										</div>
									</div>
								</div>
							{:else if workspace === 'sounds'}
								<!-- =========================== SOUNDS =========================== -->
								<div class="mx-auto w-full max-w-[1040px] space-y-3 p-3 sm:space-y-5 sm:p-5 lg:p-7">
									<header class="flex flex-wrap items-start justify-between gap-3 sm:items-end">
										<div class="min-w-0">
											<p class={EYEBROW}>Sounds</p>
											<h2
												class="mt-0.5 text-xl font-extrabold tracking-tight text-white sm:mt-1 sm:text-2xl"
											>
												Sounds &amp; collection
											</h2>
											<p class="mt-1 max-w-2xl text-xs leading-relaxed text-white/50 sm:text-sm">
												{t('collection.sounds.subtitle')}
											</p>
										</div>
										<button
											bind:this={collectionFoldersTriggerEl}
											type="button"
											class={buttonClass('primary', 'md', 'h-11 sm:h-10')}
											onclick={() => openCollectionFoldersDialog()}
											aria-haspopup="dialog"
											aria-expanded={collectionFoldersOpen}
											title="Manage music folders"
										>
											<FolderOpen class="h-4 w-4" />
											Music folders
											<span
												class="inline-flex h-5 min-w-5 items-center justify-center rounded-full border border-white/15 bg-black/20 px-1.5 font-mono text-[10px] font-semibold text-white/80 tabular-nums"
											>
												{collectionFolders.length}
											</span>
										</button>
									</header>

									{@render collectionPickErrorBanner('')}

									{#if collectionError}
										<div
											role="alert"
											class="panel flex flex-wrap items-center gap-3 rounded-3xl border-rose-400/20 p-4"
										>
											<span
												class="flex h-10 w-10 shrink-0 items-center justify-center rounded-2xl border border-rose-400/25 bg-rose-500/10 text-rose-200"
											>
												<TriangleExclamationPoint class="h-5 w-5" />
											</span>
											<div class="min-w-0 flex-1">
												<p class="text-sm font-bold text-white">Couldn't load your library</p>
												<p class="mt-0.5 text-xs text-white/55">{collectionError}</p>
											</div>
											<button
												type="button"
												class={buttonClass('secondary', 'sm')}
												onclick={() => void loadCollection()}
											>
												<RefreshCw class="h-3.5 w-3.5" />
												Try again
											</button>
										</div>
									{:else if collectionLoading && !collection}
										<div
											class="space-y-3 sm:space-y-4"
											aria-busy="true"
											aria-label="Loading Sounds library"
										>
											<div class="grid grid-cols-2 gap-2.5 sm:gap-3 xl:grid-cols-4">
												{#each [0, 1, 2, 3] as index (index)}
													<div class="skeleton h-20 rounded-2xl sm:rounded-3xl"></div>
												{/each}
											</div>
											<div class="skeleton h-32 rounded-3xl"></div>
											<div class="skeleton h-72 rounded-3xl"></div>
										</div>
									{:else if !collectionHasLibrary}
										<section class="panel rounded-[28px] p-6 text-center sm:p-10">
											<span
												class="mx-auto flex h-14 w-14 items-center justify-center rounded-2xl border border-fuchsia-300/20 bg-fuchsia-500/10 text-fuchsia-200"
											>
												<Library class="h-6 w-6" />
											</span>
											<h3 class="mt-4 text-lg font-extrabold tracking-tight text-white">
												Build your party library
											</h3>
											<p
												class="mx-auto mt-1.5 max-w-md text-xs leading-relaxed text-white/50 sm:text-sm"
											>
												{t('collection.empty.hint')}
											</p>
											<div class="mt-5 flex flex-wrap items-center justify-center gap-2">
												<button
													type="button"
													class={buttonClass('primary', 'md', 'h-11 sm:h-10')}
													onclick={() => void pickCollectionFoldersAction()}
													disabled={collectionPickBusy}
												>
													{#if collectionPickBusy}
														<LoaderCircle class="h-4 w-4 animate-spin" />
													{:else}
														<FolderPlus class="h-4 w-4" />
													{/if}
													Add music folders
												</button>
												<button
													type="button"
													class={buttonClass('secondary', 'md', 'h-11 sm:h-10')}
													onclick={() => openCollectionFoldersDialog(true)}
												>
													<FolderOpen class="h-4 w-4" />
													Enter a path
												</button>
											</div>
										</section>
									{:else}
										<section
											aria-label="Library summary"
											class="grid grid-cols-2 gap-2.5 sm:gap-3 xl:grid-cols-4"
										>
											<div
												class="panel flex items-start gap-2.5 rounded-2xl p-3 sm:rounded-3xl sm:p-4"
											>
												<span
													class="{ICON_TILE} h-9 w-9 rounded-xl text-fuchsia-200 sm:h-10 sm:w-10 sm:rounded-2xl"
												>
													<Library class="h-4 w-4 sm:h-5 sm:w-5" />
												</span>
												<div class="min-w-0">
													<p
														class="font-mono text-xl font-extrabold text-white tabular-nums sm:text-2xl"
													>
														{collectionTotalTracks}
													</p>
													<p
														class="text-[10.5px] font-semibold tracking-[0.12em] text-white/40 uppercase"
													>
														Tracks
													</p>
												</div>
											</div>
											<div
												class="panel flex items-start gap-2.5 rounded-2xl p-3 sm:rounded-3xl sm:p-4"
											>
												<span
													class="{ICON_TILE} h-9 w-9 rounded-xl text-violet-200 sm:h-10 sm:w-10 sm:rounded-2xl"
												>
													<FolderOpen class="h-4 w-4 sm:h-5 sm:w-5" />
												</span>
												<div class="min-w-0">
													<p
														class="font-mono text-xl font-extrabold text-white tabular-nums sm:text-2xl"
													>
														{collectionFolders.length}
													</p>
													<p
														class="text-[10.5px] font-semibold tracking-[0.12em] text-white/40 uppercase"
													>
														Folders
													</p>
													<p class="mt-0.5 truncate text-[10px] text-white/35">
														{collectionFolderTrackCount} local {collectionFolderTrackCount === 1
															? 'track'
															: 'tracks'}
													</p>
												</div>
											</div>
											<div
												class="panel flex items-start gap-2.5 rounded-2xl p-3 sm:rounded-3xl sm:p-4"
											>
												<span
													class="{ICON_TILE} h-9 w-9 rounded-xl text-sky-200 sm:h-10 sm:w-10 sm:rounded-2xl"
												>
													<HardDrive class="h-4 w-4 sm:h-5 sm:w-5" />
												</span>
												<div class="min-w-0">
													<p
														class="font-mono text-xl font-extrabold text-white tabular-nums sm:text-2xl"
													>
														{collectionCacheCount}
													</p>
													<p
														class="text-[10.5px] font-semibold tracking-[0.12em] text-white/40 uppercase"
													>
														Cached
													</p>
													<p class="mt-0.5 truncate text-[10px] text-white/35">Offline ready</p>
												</div>
											</div>
											<div
												class="panel flex items-start gap-2.5 rounded-2xl p-3 sm:rounded-3xl sm:p-4"
											>
												<span
													class="{ICON_TILE} h-9 w-9 rounded-xl text-emerald-200 sm:h-10 sm:w-10 sm:rounded-2xl"
												>
													<CircleCheck class="h-4 w-4 sm:h-5 sm:w-5" />
												</span>
												<div class="min-w-0">
													<p
														class="font-mono text-xl font-extrabold text-white tabular-nums sm:text-2xl"
													>
														{collectionAnalyzedCount}
													</p>
													<p
														class="text-[10.5px] font-semibold tracking-[0.12em] text-white/40 uppercase"
													>
														{t('collection.analysis.readyBadge')}
													</p>
													<p class="mt-0.5 truncate text-[10px] text-white/35">
														{#if collectionAnalyzingCount + collectionPendingCount > 0}
															{collectionAnalyzingCount + collectionPendingCount} in progress
														{:else if collectionFailedCount > 0}
															{collectionFailedCount} failed
														{:else if collectionUnanalyzedCount > 0}
															{t('collection.folder.unanalyzed', {
																count: collectionUnanalyzedCount
															})}
														{:else}
															BPM, style &amp; key
														{/if}
													</p>
												</div>
											</div>
										</section>

										<section
											aria-labelledby="collection-tracks-title"
											class="panel overflow-hidden rounded-3xl sm:rounded-[28px]"
										>
											<div class="space-y-3 border-b border-white/[0.06] p-3 sm:p-4">
												<div class="flex flex-wrap items-center justify-between gap-2">
													<div class="flex min-w-0 items-center gap-2">
														<h3
															id="collection-tracks-title"
															class="text-sm font-extrabold tracking-tight text-white sm:text-base"
														>
															Tracks
														</h3>
														<span
															class="inline-flex h-5 min-w-5 items-center justify-center rounded-full border border-white/[0.07] bg-white/[0.04] px-1.5 font-mono text-[10px] font-semibold text-white/55 tabular-nums"
														>
															{collectionTotalTracks}
														</span>
													</div>
													{#if collectionFiltersActive}
														<button
															type="button"
															class={buttonClass('ghost', 'xs')}
															onclick={clearCollectionFilters}
														>
															<X class="h-3.5 w-3.5" />
															{t('sounds.clearFilters')}
														</button>
													{/if}
												</div>

												<div class="relative">
													<Search
														class="pointer-events-none absolute top-1/2 left-3 h-4 w-4 -translate-y-1/2 text-white/35"
													/>
													<input
														value={collectionQuery}
														oninput={collectionQueryInput}
														type="search"
														maxlength="160"
														placeholder={t('sounds.searchPlaceholder')}
														autocomplete="off"
														autocapitalize="none"
														autocorrect="off"
														spellcheck="false"
														inputmode="search"
														aria-label={t('sounds.searchAria')}
														class="h-11 w-full rounded-2xl border border-white/10 bg-black/25 pr-9 pl-9 text-sm text-white placeholder:text-white/30 focus:border-fuchsia-400/60 focus:ring-2 focus:ring-fuchsia-400/20 focus:outline-none sm:h-10"
													/>
													{#if collectionQuery}
														<button
															type="button"
															class="absolute top-1/2 right-1.5 flex h-7 w-7 -translate-y-1/2 items-center justify-center rounded-full text-white/45 transition hover:bg-white/[0.08] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
															onclick={clearCollectionQuery}
															aria-label={t('sounds.clearSearchAria')}
															title={t('sounds.clearSearchAria')}
														>
															<X class="h-3.5 w-3.5" />
														</button>
													{/if}
												</div>

												<div class="flex flex-wrap items-center gap-2">
													<button
														type="button"
														role="switch"
														aria-checked={collectionLikedOnly}
														aria-label={t('sounds.likedOnlyToggle')}
														title={t('sounds.likedOnlyToggle')}
														class="inline-flex h-10 shrink-0 items-center gap-2 rounded-full border px-3 text-xs font-semibold transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none sm:h-9 {collectionLikedOnly
															? 'border-rose-400/35 bg-rose-500/15 text-rose-50'
															: 'border-white/10 bg-white/[0.04] text-white/65 hover:border-white/20 hover:bg-white/[0.08] hover:text-white'}"
														onclick={toggleCollectionLikedFilter}
													>
														<Heart
															class="h-3.5 w-3.5 shrink-0 {collectionLikedOnly
																? 'fill-current'
																: ''}"
														/>
														{t('sounds.likedOnly')}
													</button>
													<span class="text-[11px] text-white/40" aria-live="polite">
														{#if collectionServerLoading}
															<span class="inline-flex items-center gap-1.5">
																<LoaderCircle class="h-3 w-3 animate-spin" />
																{t('sounds.updating')}
															</span>
														{:else}
															{t('sounds.showing', {
																shown: displayedCollectionTracks.length,
																total: collectionResultTotal,
																tracks: collectionResultTotal === 1 ? 'track' : 'tracks'
															})}
														{/if}
													</span>
												</div>

												<div
													class="grid grid-cols-2 gap-2 sm:grid-cols-3 sm:gap-3 xl:grid-cols-4"
													role="group"
													aria-label={t('sounds.filtersAria')}
												>
													<label class="block min-w-0">
														<span
															class="text-[10px] font-semibold tracking-[0.14em] text-white/40 uppercase"
														>
															{t('sounds.source')}
														</span>
														<select
															value={collectionOrigin}
															onchange={(event) => collectionFilterSelectChange(event, 'origin')}
															class="mt-1 h-11 w-full rounded-2xl border border-white/10 bg-[#120f1c] px-3 text-xs font-medium text-white/85 focus:border-fuchsia-400/60 focus:ring-2 focus:ring-fuchsia-400/20 focus:outline-none sm:h-10"
														>
															{#each COLLECTION_ORIGINS as option (option.value)}
																<option value={option.value}>{option.label}</option>
															{/each}
														</select>
													</label>
													<label class="block min-w-0">
														<span
															class="text-[10px] font-semibold tracking-[0.14em] text-white/40 uppercase"
														>
															{t('sounds.style')}
														</span>
														<select
															value={collectionStyle}
															onchange={(event) => collectionFilterSelectChange(event, 'style')}
															class="mt-1 h-11 w-full rounded-2xl border border-white/10 bg-[#120f1c] px-3 text-xs font-medium text-white/85 focus:border-fuchsia-400/60 focus:ring-2 focus:ring-fuchsia-400/20 focus:outline-none sm:h-10"
														>
															<option value="all">{t('sounds.allStyles')}</option>
															{#each collectionStyles as style (style)}
																<option value={style}>{styleTagLabel(style)}</option>
															{/each}
														</select>
													</label>
													<label class="block min-w-0">
														<span
															class="text-[10px] font-semibold tracking-[0.14em] text-white/40 uppercase"
														>
															{t('sounds.artist')}
														</span>
														<select
															value={collectionArtist}
															onchange={(event) => collectionFilterSelectChange(event, 'artist')}
															class="mt-1 h-11 w-full rounded-2xl border border-white/10 bg-[#120f1c] px-3 text-xs font-medium text-white/85 focus:border-fuchsia-400/60 focus:ring-2 focus:ring-fuchsia-400/20 focus:outline-none sm:h-10"
														>
															<option value="all">{t('sounds.allArtists')}</option>
															{#each collectionArtists as artist (artist)}
																<option value={artist}>{artist}</option>
															{/each}
														</select>
													</label>
													<label class="block min-w-0">
														<span
															class="text-[10px] font-semibold tracking-[0.14em] text-white/40 uppercase"
														>
															{t('sounds.album')}
														</span>
														<select
															value={collectionAlbum}
															onchange={(event) => collectionFilterSelectChange(event, 'album')}
															class="mt-1 h-11 w-full rounded-2xl border border-white/10 bg-[#120f1c] px-3 text-xs font-medium text-white/85 focus:border-fuchsia-400/60 focus:ring-2 focus:ring-fuchsia-400/20 focus:outline-none sm:h-10"
														>
															<option value="all">{t('sounds.allAlbums')}</option>
															{#each collectionAlbums as album (album)}
																<option value={album}>{album}</option>
															{/each}
														</select>
													</label>
													<label class="block min-w-0">
														<span
															class="text-[10px] font-semibold tracking-[0.14em] text-white/40 uppercase"
														>
															{t('sounds.genre')}
														</span>
														<select
															value={collectionGenre}
															onchange={(event) => collectionFilterSelectChange(event, 'genre')}
															class="mt-1 h-11 w-full rounded-2xl border border-white/10 bg-[#120f1c] px-3 text-xs font-medium text-white/85 focus:border-fuchsia-400/60 focus:ring-2 focus:ring-fuchsia-400/20 focus:outline-none sm:h-10"
														>
															<option value="all">{t('sounds.allGenres')}</option>
															{#each collectionGenres as genre (genre)}
																<option value={genre}>{genre}</option>
															{/each}
														</select>
													</label>
													<label class="block min-w-0">
														<span
															class="text-[10px] font-semibold tracking-[0.14em] text-white/40 uppercase"
														>
															{t('sounds.format')}
														</span>
														<select
															value={collectionFormat}
															onchange={(event) => collectionFilterSelectChange(event, 'format')}
															class="mt-1 h-11 w-full rounded-2xl border border-white/10 bg-[#120f1c] px-3 text-xs font-medium text-white/85 focus:border-fuchsia-400/60 focus:ring-2 focus:ring-fuchsia-400/20 focus:outline-none sm:h-10"
														>
															<option value="all">{t('sounds.allFormats')}</option>
															{#each collectionFormats as format (format)}
																<option value={format}>{format}</option>
															{/each}
														</select>
													</label>
													<label class="block min-w-0">
														<span
															class="text-[10px] font-semibold tracking-[0.14em] text-white/40 uppercase"
														>
															{t('sounds.yearFrom')}
														</span>
														<input
															value={collectionYearFrom}
															oninput={(event) => collectionYearInput(event, 'from')}
															type="number"
															min="1000"
															max="2999"
															step="1"
															inputmode="numeric"
															placeholder={t('sounds.yearPlaceholder')}
															aria-label={t('sounds.yearFrom')}
															class="mt-1 h-11 w-full rounded-2xl border border-white/10 bg-black/25 px-3 font-mono text-xs text-white placeholder:text-white/25 focus:border-fuchsia-400/60 focus:ring-2 focus:ring-fuchsia-400/20 focus:outline-none sm:h-10"
														/>
													</label>
													<label class="block min-w-0">
														<span
															class="text-[10px] font-semibold tracking-[0.14em] text-white/40 uppercase"
														>
															{t('sounds.yearTo')}
														</span>
														<input
															value={collectionYearTo}
															oninput={(event) => collectionYearInput(event, 'to')}
															type="number"
															min="1000"
															max="2999"
															step="1"
															inputmode="numeric"
															placeholder={t('sounds.yearPlaceholder')}
															aria-label={t('sounds.yearTo')}
															class="mt-1 h-11 w-full rounded-2xl border border-white/10 bg-black/25 px-3 font-mono text-xs text-white placeholder:text-white/25 focus:border-fuchsia-400/60 focus:ring-2 focus:ring-fuchsia-400/20 focus:outline-none sm:h-10"
														/>
													</label>
													<label class="block min-w-0">
														<span
															class="text-[10px] font-semibold tracking-[0.14em] text-white/40 uppercase"
														>
															{t('sounds.sort')}
														</span>
														<select
															value={collectionSort}
															onchange={(event) => collectionFilterSelectChange(event, 'sort')}
															class="mt-1 h-11 w-full rounded-2xl border border-white/10 bg-[#120f1c] px-3 text-xs font-medium text-white/85 focus:border-fuchsia-400/60 focus:ring-2 focus:ring-fuchsia-400/20 focus:outline-none sm:h-10"
														>
															{#each COLLECTION_SORTS as option (option.value)}
																<option value={option.value}>{option.label}</option>
															{/each}
														</select>
													</label>
												</div>

												{#if collectionActiveFilterChips.length > 0}
													<div
														class="flex flex-wrap items-center gap-1.5"
														role="group"
														aria-label={t('sounds.activeFilters')}
													>
														{#each collectionActiveFilterChips as chip (chip.key)}
															<button
																type="button"
																class="inline-flex h-8 max-w-full items-center gap-1.5 rounded-full border border-fuchsia-300/20 bg-fuchsia-500/[0.08] px-2.5 text-[11px] font-semibold text-fuchsia-100/90 transition hover:border-fuchsia-300/35 hover:bg-fuchsia-500/15 focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
																onclick={() => removeCollectionFilter(chip.key)}
																aria-label={t('sounds.removeFilter', { filter: chip.label })}
																title={t('sounds.removeFilter', { filter: chip.label })}
															>
																<span class="max-w-[13rem] truncate">{chip.label}</span>
																<X class="h-3 w-3 shrink-0" />
															</button>
														{/each}
														<button
															type="button"
															class={buttonClass('ghost', 'xs')}
															onclick={clearCollectionFilters}
														>
															<Eraser class="h-3.5 w-3.5" />
															{t('sounds.clearFilters')}
														</button>
													</div>
												{/if}

												{#if collectionServerSupported === false}
													<p class="text-[10.5px] leading-relaxed text-white/35">
														{t('sounds.fallbackNotice')}
													</p>
												{/if}

												{#if collectionServerError}
													<div
														role="alert"
														class="flex flex-wrap items-center justify-between gap-2 rounded-2xl border border-rose-400/25 bg-rose-500/[0.1] px-3 py-2 text-[11px] leading-relaxed text-rose-100"
													>
														<span class="min-w-0 flex-1">
															{t('sounds.queryError')} · {collectionServerError}
														</span>
														<button
															type="button"
															class={buttonClass('secondary', 'xs')}
															onclick={() => void refreshCollectionQuery()}
														>
															{t('sounds.retry')}
														</button>
													</div>
												{/if}
											</div>

											{#if displayedCollectionTracks.length === 0}
												{#if collectionServerLoading || collectionLoading}
													<div
														class="space-y-2 p-3"
														aria-busy="true"
														aria-label="Loading library tracks"
													>
														{#each [0, 1, 2] as index (index)}
															<div
																class="flex items-center gap-3 rounded-2xl border border-white/[0.04] bg-white/[0.025] p-2.5"
															>
																<div class="skeleton h-12 w-12 shrink-0 rounded-2xl"></div>
																<div class="min-w-0 flex-1 space-y-2">
																	<div class="skeleton h-3.5 w-3/5 rounded-full"></div>
																	<div class="skeleton h-3 w-2/5 rounded-full"></div>
																</div>
															</div>
														{/each}
													</div>
												{:else}
													<div class="px-4 py-10 text-center">
														<span
															class="mx-auto flex h-11 w-11 items-center justify-center rounded-2xl border border-white/[0.07] bg-white/[0.04] text-white/35"
														>
															<Search class="h-5 w-5" />
														</span>
														<p class="mt-3 text-sm font-semibold text-white/80">
															{t('sounds.noMatches')}
														</p>
														<p class="mx-auto mt-1 max-w-sm text-xs leading-relaxed text-white/45">
															{t('sounds.noMatchesDetail')}
														</p>
														<button
															type="button"
															class={buttonClass('secondary', 'sm', 'mt-3')}
															onclick={clearCollectionFilters}
														>
															{t('sounds.clearFilters')}
														</button>
													</div>
												{/if}
											{:else}
												<ul
													class="divide-y divide-white/[0.06]"
													aria-busy={collectionServerLoading || collectionServerLoadingMore}
												>
													{#each displayedCollectionTracks as track (track.key)}
														{const qState = $derived(queueState(track.provider, track.source_id))}
														{const queueBusy = $derived(qState === 'submitting')}
														{const likeBusy = $derived(collectionLikeBusyKey === track.key)}
														{const likedNow = $derived(trackLiked(track))}
														{const likeCount = $derived(trackLikeCount(track))}
														{const formatLabel = $derived(trackFormatLabel(track))}
														{const yearValue = $derived(trackYear(track))}
														<li
															class="flex flex-wrap items-start gap-3 px-3 py-3 sm:flex-nowrap sm:px-4 sm:py-3.5"
														>
															<TrackThumb
																baseUrl={localBaseUrl}
																provider={track.provider}
																sourceId={track.source_id}
																label={track.title}
																class="h-12 w-12 rounded-2xl text-sm ring-1 ring-white/10 sm:h-14 sm:w-14"
															/>
															<div class="min-w-0 flex-1">
																<div class="flex flex-wrap items-center gap-x-2 gap-y-1">
																	<p
																		class="min-w-0 truncate text-sm font-bold text-white"
																		title={track.title}
																	>
																		{track.title}
																	</p>
																	<SearchSourceBadges
																		cached={track.origin === 'cache'}
																		local={track.origin === 'folder'}
																	/>
																	{#if track.origin === 'folder' && !track.cached}
																		<span
																			class="inline-flex shrink-0 items-center gap-1 rounded-full border border-rose-400/25 bg-rose-500/10 px-2 py-0.5 text-[9.5px] font-bold tracking-wide text-rose-100 uppercase"
																		>
																			<TriangleExclamationPoint class="h-2.5 w-2.5" />
																			Missing file
																		</span>
																	{/if}
																</div>
																<p
																	class="mt-0.5 flex flex-wrap items-center gap-x-1.5 gap-y-0.5 text-[11.5px] text-white/55"
																>
																	{#if cleanArtist(track.artist)}
																		<ArtistLink
																			artist={track.artist}
																			onopen={openArtist}
																			class="max-w-full text-white/75"
																		/>
																	{:else}
																		<span class="truncate text-white/75">
																			{t('discovery.unknownArtist')}
																		</span>
																	{/if}
																	<span aria-hidden="true" class="text-white/25">·</span>
																	<span class="truncate">
																		{track.origin === 'cache'
																			? 'Cached offline'
																			: track.folder_name || 'Local folder'}
																	</span>
																	{#if track.duration_secs != null}
																		<span aria-hidden="true" class="text-white/25">·</span>
																		<span class="font-mono text-[10.5px] tabular-nums">
																			{formatDuration(track.duration_secs)}
																		</span>
																	{/if}
																	{#if track.origin === 'folder' && track.file_size != null}
																		<span aria-hidden="true" class="hidden text-white/25 sm:inline">
																			·
																		</span>
																		<span
																			class="hidden font-mono text-[10px] text-white/35 sm:inline"
																		>
																			{formatCollectionSize(track.file_size)}
																		</span>
																	{/if}
																</p>
																{#if track.album || track.album_artist || track.genre || yearValue != null || track.track_number != null || formatLabel}
																	<div
																		class="mt-1 flex flex-wrap items-center gap-1.5 text-[10px] text-white/50"
																		aria-label={t('sounds.metadataLabel')}
																	>
																		{#if track.album}
																			<span
																				class="max-w-[14rem] truncate rounded-full border border-white/[0.06] bg-white/[0.03] px-2 py-0.5"
																				title="{t('sounds.album')}: {track.album}"
																			>
																				{track.album}
																			</span>
																		{/if}
																		{#if track.album_artist && track.album_artist !== track.artist}
																			<span
																				class="max-w-[12rem] truncate rounded-full border border-white/[0.06] bg-white/[0.03] px-2 py-0.5"
																				title="{t(
																					'sounds.metadataAlbumArtist'
																				)}: {track.album_artist}"
																			>
																				{t('sounds.metadataAlbumArtist')}: {track.album_artist}
																			</span>
																		{/if}
																		{#if yearValue != null}
																			<span
																				class="rounded-full border border-white/[0.06] bg-white/[0.03] px-2 py-0.5 font-mono tabular-nums"
																				title="Year"
																			>
																				{yearValue}
																			</span>
																		{/if}
																		{#if track.genre}
																			<span
																				class="max-w-[10rem] truncate rounded-full border border-white/[0.06] bg-white/[0.03] px-2 py-0.5"
																				title="Genre: {track.genre}"
																			>
																				{track.genre}
																			</span>
																		{/if}
																		{#if track.track_number != null}
																			<span class="font-mono text-[10px] text-white/40">
																				{track.disc_number != null
																					? t('sounds.metadataDiscTrack', {
																							disc: track.disc_number,
																							track: track.track_number
																						})
																					: t('sounds.metadataTrack', {
																							track: track.track_number
																						})}
																			</span>
																		{/if}
																		{#if formatLabel || localTrackQuality(track)}
																			<QualityBadge
																				quality={localTrackQuality(track)}
																				label={formatLabel ?? undefined}
																				compact
																			/>
																		{/if}
																	</div>
																{/if}
																<div class="mt-1.5 flex flex-wrap items-center gap-1.5">
																	{#if track.analysis_state === 'analyzing'}
																		<span
																			class="inline-flex items-center gap-1 text-[10.5px] font-semibold text-fuchsia-200"
																		>
																			<LoaderCircle class="h-3 w-3 animate-spin" />
																			{t('collection.analysis.analyzingBadge')}
																			{collectionStageLabel(track.analysis_stage)}
																			{#if track.analysis_progress != null}
																				{Math.round(clamp01(track.analysis_progress) * 100)}%
																			{/if}
																		</span>
																	{:else if track.analysis_state === 'pending'}
																		<span
																			class="inline-flex items-center gap-1 text-[10.5px] text-white/45"
																		>
																			<Clock3 class="h-3 w-3" />
																			{track.origin === 'cache'
																				? 'Not analyzed yet'
																				: t('collection.analysis.queuedBadge')}
																		</span>
																	{:else if track.analysis_state === 'unanalyzed'}
																		<span
																			class="inline-flex items-center gap-1 text-[10.5px] text-white/45"
																			title={t('collection.analysis.onDemand')}
																		>
																			<Activity class="h-3 w-3 opacity-60" />
																			{t('collection.analysis.unanalyzedBadge')}
																		</span>
																	{:else if track.analysis_state === 'failed'}
																		<span
																			class="inline-flex items-center gap-1 text-[10.5px] text-rose-200/80"
																			title={track.analysis_error ?? undefined}
																		>
																			<TriangleExclamationPoint class="h-3 w-3" />
																			{t('collection.analysis.failedBadge')}
																		</span>
																	{:else}
																		<span
																			class="inline-flex items-center gap-1 text-[10.5px] text-emerald-200/80"
																			title={track.analysis_source
																				? `Analysis source: ${track.analysis_source}`
																				: undefined}
																		>
																			<CircleCheck class="h-3 w-3" />
																			{t('collection.analysis.readyBadge')}
																		</span>
																	{/if}
																	{#if track.bpm != null}
																		<span
																			class="rounded-full border border-white/[0.07] bg-white/[0.04] px-2 py-0.5 font-mono text-[10px] font-semibold text-white/70 tabular-nums"
																		>
																			{Math.round(track.bpm)} BPM
																		</span>
																	{/if}
																	{#if track.key_camelot || track.musical_key}
																		<span
																			class="rounded-full border border-white/[0.07] bg-white/[0.04] px-2 py-0.5 text-[10px] font-semibold text-white/65"
																		>
																			{[track.key_camelot, track.musical_key]
																				.filter(Boolean)
																				.join(' · ')}
																		</span>
																	{/if}
																	{#each track.style_tags.slice(0, 3) as tag, tagIndex (tag + ':' + tagIndex)}
																		<span
																			class="max-w-[9rem] truncate rounded-full border border-fuchsia-300/15 bg-fuchsia-500/[0.08] px-2 py-0.5 text-[10px] font-semibold text-fuchsia-100/85"
																			title={styleTagLabel(tag)}
																		>
																			{styleTagLabel(tag)}
																		</span>
																	{/each}
																	{#if track.style_tags.length > 3}
																		<span class="text-[10px] text-white/35">
																			+{track.style_tags.length - 3}
																		</span>
																	{/if}
																</div>
																{#if track.analysis_state === 'analyzing'}
																	<div
																		class="mt-1.5 h-1 w-full max-w-[260px] overflow-hidden rounded-full bg-white/[0.08]"
																	>
																		<div
																			class="bg-accent-gradient h-full rounded-full transition-[width] duration-300"
																			style="width: {Math.round(
																				clamp01(track.analysis_progress ?? 0.05) * 100
																			)}%"
																		></div>
																	</div>
																{/if}
															</div>
															<div class="ml-auto flex shrink-0 items-center gap-1.5 sm:ml-0">
																<button
																	type="button"
																	class="inline-flex h-11 shrink-0 items-center justify-center gap-1.5 rounded-full border px-2.5 text-[11px] font-semibold transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:pointer-events-none disabled:opacity-40 sm:h-9 {likedNow
																		? 'border-rose-400/40 bg-rose-500/15 text-rose-100 hover:bg-rose-500/25'
																		: 'border-white/10 bg-white/[0.04] text-white/65 hover:bg-white/[0.09] hover:text-white'}"
																	onclick={() => void toggleCollectionTrackLike(track)}
																	disabled={collectionLikeBusyKey !== null}
																	aria-pressed={likedNow}
																	aria-label={likedNow
																		? t('sounds.unlikeAria', { title: track.title })
																		: t('sounds.likeAria', { title: track.title })}
																	title={likedNow
																		? t('sounds.unlikeAria', { title: track.title })
																		: t('sounds.likeAria', { title: track.title })}
																>
																	{#if likeBusy}
																		<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
																	{:else}
																		<Heart
																			class="h-3.5 w-3.5 shrink-0 {likedNow ? 'fill-current' : ''}"
																		/>
																	{/if}
																	<span class="font-mono text-[10px] tabular-nums">
																		{likeCount}
																	</span>
																</button>
																<button
																	type="button"
																	class={buttonClass(
																		qState === 'idle' && track.cached ? 'primary' : 'secondary',
																		'sm',
																		'h-11 px-3.5 sm:h-9 sm:px-3'
																	)}
																	onclick={() => queueCollectionTrackAction(track)}
																	disabled={!track.cached ||
																		submittingKey != null ||
																		qState !== 'idle'}
																	title={!track.cached
																		? t('queue.missingFile')
																		: qState === 'playing'
																			? t('queue.playingTitle')
																			: qState === 'queued'
																				? t('queue.alreadyQueuedTitle')
																				: t('queue.addToQueueTitle')}
																	aria-label={qState === 'playing'
																		? t('queue.playingAria', { title: track.title })
																		: qState === 'queued'
																			? t('queue.queuedAria', { title: track.title })
																			: qState === 'submitting'
																				? t('queue.addingAria', { title: track.title })
																				: t('queue.addAria', { title: track.title })}
																>
																	{#if queueBusy || qState === 'submitting'}
																		<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
																	{:else if qState === 'playing'}
																		<Play class="h-3.5 w-3.5 fill-current" />
																	{:else if qState === 'queued'}
																		<Check class="h-3.5 w-3.5" />
																	{:else}
																		<Plus class="h-3.5 w-3.5" />
																	{/if}
																	{queueBusy || qState === 'submitting'
																		? t('queue.adding')
																		: qState === 'playing'
																			? t('queue.playing')
																			: qState === 'queued'
																				? t('queue.queued')
																				: t('queue.add')}
																</button>
															</div>
														</li>
													{/each}
												</ul>
											{/if}

											{#if collectionHasMore}
												<div
													class="flex flex-wrap items-center justify-between gap-2 border-t border-white/[0.06] p-3 sm:p-4"
												>
													<button
														type="button"
														class={buttonClass('secondary', 'sm', 'h-11 sm:h-9')}
														onclick={() => void loadMoreCollectionAction()}
														disabled={collectionServerLoading || collectionServerLoadingMore}
														aria-busy={collectionServerLoadingMore}
														aria-label={collectionRemainingCount > 0
															? t('sounds.loadMoreRemaining', {
																	remaining: collectionRemainingCount
																})
															: t('sounds.loadMore')}
													>
														{#if collectionServerLoadingMore}
															<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
															{t('sounds.loadingMore')}
														{:else}
															<ChevronDown class="h-3.5 w-3.5" />
															{collectionRemainingCount > 0
																? t('sounds.loadMoreRemaining', {
																		remaining: collectionRemainingCount
																	})
																: t('sounds.loadMore')}
														{/if}
													</button>
													<span class="sr-only" role="status" aria-live="polite">
														{collectionServerLoadingMore ? t('sounds.loadingMoreStatus') : ''}
													</span>
												</div>
											{/if}
										</section>
									{/if}
								</div>
							{:else if workspace === 'history'}
								<!-- =========================== HISTORY =========================== -->
								<div class="mx-auto w-full max-w-[1000px] space-y-3 p-3 sm:space-y-5 sm:p-5 lg:p-7">
									<header class="flex flex-wrap items-start justify-between gap-3 sm:items-end">
										<div class="min-w-0">
											<p class={EYEBROW}>History</p>
											<h2
												class="mt-0.5 text-xl font-extrabold tracking-tight text-white sm:mt-1 sm:text-2xl"
											>
												Playback history
											</h2>
											<p class="mt-1 max-w-2xl text-xs leading-relaxed text-white/50 sm:text-sm">
												Unique tracks with their latest play first. Replays reuse cached audio when
												available.
											</p>
										</div>
										{#if booted && deduplicatedHistory.length > 0}
											<div class="flex flex-wrap items-center gap-2">
												<span
													class="inline-flex h-7 items-center rounded-full border border-violet-300/20 bg-violet-500/10 px-2.5 text-[11px] font-semibold text-violet-100 tabular-nums"
												>
													{deduplicatedHistory.length} unique
													{deduplicatedHistory.length === 1 ? 'track' : 'tracks'}
												</span>
												{#if historyDuplicateCount > 0}
													<span
														class="inline-flex h-7 items-center rounded-full border border-white/[0.08] bg-white/[0.04] px-2.5 text-[11px] font-semibold text-white/55 tabular-nums"
														title="Older plays of the same track are hidden"
													>
														{historyDuplicateCount} older
														{historyDuplicateCount === 1 ? 'play' : 'plays'} collapsed
													</span>
												{/if}
												<span
													class="inline-flex h-7 items-center rounded-full border border-emerald-400/20 bg-emerald-500/10 px-2.5 text-[11px] font-semibold text-emerald-100 tabular-nums"
													title="Cached tracks can be replayed offline"
												>
													{historyCachedCount} offline ready
												</span>
											</div>
										{/if}
									</header>

									{#if !booted}
										<div
											class="panel space-y-2 rounded-3xl p-3 sm:rounded-[28px] sm:p-4"
											aria-busy="true"
											aria-label="Loading playback history"
										>
											{#each [0, 1, 2, 3] as index (index)}
												<div
													class="flex items-center gap-3 rounded-2xl border border-white/[0.04] bg-white/[0.025] p-2.5"
												>
													<div class="skeleton h-14 w-14 shrink-0 rounded-2xl"></div>
													<div class="min-w-0 flex-1 space-y-2">
														<div class="skeleton h-3.5 w-4/5 rounded-full"></div>
														<div class="skeleton h-3 w-1/2 rounded-full"></div>
													</div>
												</div>
											{/each}
										</div>
									{:else if history.length === 0}
										<section class="panel rounded-[28px] p-6 text-center sm:p-10">
											<span
												class="mx-auto flex h-14 w-14 items-center justify-center rounded-2xl border border-white/[0.07] bg-white/[0.04] text-white/40"
											>
												<HistoryIcon class="h-6 w-6" />
											</span>
											<h3 class="mt-4 text-lg font-extrabold tracking-tight text-white">
												No history yet
											</h3>
											<p
												class="mx-auto mt-1.5 max-w-md text-xs leading-relaxed text-white/50 sm:text-sm"
											>
												Tracks appear here once they start playing. Each track keeps only its latest
												play and can be re-added to the queue with one click.
											</p>
											<button
												type="button"
												class={buttonClass('secondary', 'md', 'mt-5')}
												onclick={() => selectWorkspace('search')}
											>
												<Search class="h-4 w-4" />
												Search a track
											</button>
										</section>
									{:else}
										<section class="panel overflow-hidden rounded-3xl sm:rounded-[28px]">
											<div class="space-y-2 border-b border-white/[0.06] p-3 sm:p-4">
												<div class="relative">
													<Search
														class="pointer-events-none absolute top-1/2 left-3 h-4 w-4 -translate-y-1/2 text-white/35"
													/>
													<input
														bind:this={historyInputEl}
														bind:value={historyQuery}
														type="search"
														maxlength="120"
														placeholder="Search title, artist, guest, provider, round, outcome…"
														autocomplete="off"
														autocapitalize="none"
														autocorrect="off"
														spellcheck="false"
														inputmode="search"
														enterkeyhint="search"
														aria-label="Search playback history"
														class="h-11 w-full rounded-2xl border border-white/10 bg-black/25 pr-10 pl-9 text-sm text-white placeholder:text-white/30 focus:border-fuchsia-400/60 focus:ring-2 focus:ring-fuchsia-400/20 focus:outline-none sm:h-10"
														onkeydown={handleHistorySearchKeydown}
													/>
													{#if historyQuery}
														<button
															type="button"
															class="absolute top-1/2 right-1.5 flex h-8 w-8 -translate-y-1/2 items-center justify-center rounded-full text-white/45 transition hover:bg-white/[0.08] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
															onclick={() => {
																historyQuery = '';
																historyInputEl?.focus();
															}}
															aria-label="Clear history search"
															title="Clear search"
														>
															<X class="h-3.5 w-3.5" />
														</button>
													{/if}
												</div>
												<p class="text-[11px] text-white/40">
													Showing {filteredHistory.length} of {deduplicatedHistory.length} unique
													{deduplicatedHistory.length === 1 ? 'track' : 'tracks'}
													{#if historyDuplicateCount > 0}
														· older duplicates hidden
													{/if}
												</p>
											</div>

											{#if filteredHistory.length === 0}
												<div class="px-4 py-10 text-center">
													<span
														class="mx-auto flex h-11 w-11 items-center justify-center rounded-2xl border border-white/[0.07] bg-white/[0.04] text-white/35"
													>
														<Search class="h-5 w-5" />
													</span>
													<p class="mt-3 text-sm font-semibold text-white/80">
														No matching history
													</p>
													<p class="mx-auto mt-1 max-w-sm text-xs leading-relaxed text-white/45">
														Nothing matches “{historyQuery.trim()}”. Try a title, artist, guest,
														provider, round or outcome.
													</p>
													<button
														type="button"
														class={buttonClass('secondary', 'sm', 'mt-3')}
														onclick={() => {
															historyQuery = '';
															historyInputEl?.focus();
														}}
													>
														Clear search
													</button>
												</div>
											{:else}
												<ol class="divide-y divide-white/[0.06]">
													{#each filteredHistory as entry (entry.id)}
														{const state = $derived(queueState(entry.provider, entry.source_id))}
														{const busy = $derived(state === 'submitting')}
														{const playedLabel = $derived(
															formatHistoryTimestamp(entry.played_at_secs)
														)}
														{const replayBlocked = $derived(!entry.cached && !browserOnline)}
														{const outcome = $derived(historyOutcome(entry))}
														{const likeCount = $derived(historyLikeCount(entry))}
														{const outcomeLabel = $derived(historyOutcomeLabel(outcome))}
														<li
															class="rise-in flex flex-wrap items-center gap-3 px-3 py-3.5 transition duration-150 sm:flex-nowrap sm:px-4"
														>
															<TrackThumb
																baseUrl={localBaseUrl}
																provider={entry.provider}
																sourceId={entry.source_id}
																label={entry.title}
																class="h-14 w-14 rounded-2xl text-base ring-1 ring-white/10"
															/>
															<div class="min-w-0 flex-1">
																<div class="flex min-w-0 items-start gap-2">
																	<p
																		class="line-clamp-2 min-w-0 flex-1 text-sm leading-snug font-bold [overflow-wrap:anywhere] text-white/95 sm:line-clamp-1"
																		title={entry.title}
																	>
																		{entry.title}
																	</p>
																	{#if playedLabel}
																		<span
																			class="mt-0.5 shrink-0 text-[10.5px] whitespace-nowrap text-white/40"
																			title={historyTimestampTitle(entry.played_at_secs)}
																		>
																			{playedLabel}
																		</span>
																	{/if}
																</div>
																<p
																	class="mt-1 flex min-w-0 flex-wrap items-center gap-x-1.5 gap-y-0.5 text-[11.5px] text-white/50"
																>
																	{#if cleanArtist(entry.artist)}
																		<ArtistLink
																			artist={entry.artist}
																			onopen={openArtist}
																			class="max-w-full text-white/70"
																		/>
																		<span aria-hidden="true" class="text-white/25">·</span>
																	{/if}
																	<span class="truncate">
																		{entry.display_name?.trim() || entry.participant || 'a guest'}
																	</span>
																	<span aria-hidden="true" class="text-white/25">·</span>
																	<span class="shrink-0">{providerLabel(entry.provider)}</span>
																</p>
																<div class="mt-2 flex flex-wrap items-center gap-1.5">
																	<span
																		class="inline-flex h-5 items-center rounded-full border border-white/[0.08] bg-white/[0.04] px-2 text-[10px] font-semibold text-white/55"
																	>
																		Round {entry.round}
																	</span>
																	<span
																		class="inline-flex h-5 items-center rounded-full border px-2 text-[10px] font-semibold {historyOutcomeTone(
																			outcome
																		)}"
																		title={outcome === 'skipped_by_vote'
																			? historySkipTitle(entry)
																			: undefined}
																	>
																		{outcomeLabel}
																	</span>
																	{#if entry.cached || entry.origin === 'folder'}
																		<SearchSourceBadges
																			cached={entry.cached}
																			origin={entry.origin ?? null}
																			local={entry.origin === 'folder'}
																		/>
																	{:else}
																		<span
																			class="inline-flex h-5 items-center gap-1 rounded-full border border-white/[0.08] bg-white/[0.04] px-2 text-[10px] font-semibold text-white/45"
																			title={t('badges.notCachedTitle')}
																		>
																			{t('badges.notCached')}
																		</span>
																	{/if}
																	{#if entry.liked || likeCount > 0}
																		<span
																			class="inline-flex h-5 items-center gap-1 rounded-full border px-2 text-[10px] font-semibold {entry.liked
																				? 'border-rose-400/25 bg-rose-500/10 text-rose-100'
																				: 'border-white/[0.08] bg-white/[0.04] text-white/60'}"
																			title={`Liked by ${likeCount}`}
																			aria-label={`Liked by ${likeCount}`}
																		>
																			<Heart class="h-3 w-3 fill-current" />
																			<span class="font-mono tabular-nums">{likeCount}</span>
																		</span>
																	{/if}
																</div>
															</div>
															<button
																type="button"
																class={buttonClass(
																	state === 'idle' ? 'primary' : 'success',
																	'sm',
																	'h-11 px-3.5 sm:h-9 sm:px-3'
																)}
																disabled={submittingKey != null ||
																	state !== 'idle' ||
																	replayBlocked}
																onclick={() => replayHistoryEntry(entry)}
																aria-label={replayBlocked
																	? t('queue.notCachedOfflineAria', { title: entry.title })
																	: state === 'submitting'
																		? t('queue.addingAria', { title: entry.title })
																		: state === 'playing'
																			? t('queue.playingAria', { title: entry.title })
																			: state === 'queued'
																				? t('queue.queuedAria', { title: entry.title })
																				: t('queue.replayAria', { title: entry.title })}
																title={replayBlocked
																	? t('queue.offlineReplayTitle')
																	: state === 'playing'
																		? t('queue.playingTitle')
																		: state === 'queued'
																			? t('queue.alreadyQueuedTitle')
																			: state === 'submitting'
																				? t('queue.adding')
																				: t('queue.replay')}
															>
																{#if busy}
																	<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
																{:else if state === 'playing' || state === 'queued'}
																	<Check class="h-3.5 w-3.5" />
																{:else}
																	<Plus class="h-3.5 w-3.5" />
																{/if}
																{replayStateLabel(state, replayBlocked)}
															</button>
														</li>
													{/each}
												</ol>
											{/if}
										</section>
									{/if}
								</div>
							{:else if workspace === 'share'}
								<!-- =========================== SHARE =========================== -->
								<div class="mx-auto w-full max-w-[980px] space-y-3 p-3 sm:space-y-5 sm:p-5 lg:p-7">
									<header>
										<p class={EYEBROW}>Share</p>
										<h2
											class="mt-0.5 text-xl font-extrabold tracking-tight text-white sm:mt-1 sm:text-2xl"
										>
											Party access &amp; TV screen
										</h2>
										<p class="mt-1 text-xs text-white/50 sm:hidden">
											Invite guests and share the TV screen. Runtime controls are in Settings.
										</p>
										<p class="mt-1 hidden text-sm text-white/50 sm:block">
											Invite links, QR codes and read-only TV screen links. Runtime controls live in
											Settings; the guest invite QR and copy button live in the left sidebar on
											desktop and appear below on mobile.
										</p>
									</header>

									{#if runtime?.preferred_port_fallback}
										<div
											role="status"
											class="flex flex-wrap items-start gap-2.5 rounded-2xl border border-amber-400/25 bg-amber-400/10 px-3 py-2.5 text-amber-50/90 sm:gap-3 sm:px-3.5 sm:py-3"
										>
											<TriangleExclamationPoint class="mt-0.5 h-4 w-4 shrink-0 text-amber-200" />
											<div class="min-w-0 flex-1">
												<p class="text-xs font-semibold text-amber-100 sm:text-sm">
													Preferred port unavailable — reshare the new invite link/QR
												</p>
												<p class="mt-0.5 text-[11px] leading-relaxed text-amber-100/70 sm:text-xs">
													The party started on {runtime.info?.port != null
														? `port ${runtime.info.port}`
														: 'an alternate port'}{runtime.preferred_port
														? ` instead of preferred port ${runtime.preferred_port}`
														: ''}. Old links may not reach the party. Share the new QR code or reset
													the preferred port in Settings.
												</p>
											</div>
											<button
												type="button"
												class={buttonClass('secondary', 'xs')}
												onclick={openRuntimeSettings}
												title="Open party runtime controls in Settings"
											>
												Runtime settings
											</button>
										</div>
									{/if}

									<div
										class="grid grid-cols-2 gap-1 rounded-2xl border border-white/[0.07] bg-black/25 p-1 sm:hidden"
										role="group"
										aria-label="Share sections"
									>
										{#each SHARE_TABS as tab (tab.id)}
											<button
												type="button"
												class="h-9 rounded-xl px-2 text-xs font-semibold transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none {shareMobileTab ===
												tab.id
													? 'bg-accent-gradient text-white shadow-[0_8px_24px_-10px_rgba(217,70,239,0.8)]'
													: 'text-white/55 hover:bg-white/[0.06] hover:text-white'}"
												aria-pressed={shareMobileTab === tab.id}
												onclick={() => (shareMobileTab = tab.id)}
											>
												{tab.label}
											</button>
										{/each}
									</div>

									<div class="space-y-3 sm:space-y-5">
										{#if booted}
											<div class="sm:block lg:hidden {shareMobileTab === 'invite' ? '' : 'hidden'}">
												<InviteCard
													active={Boolean(guestInfo)}
													opening={Boolean(partyActive && !guestInfo)}
													qrSvg={displayedQrSvg}
													usingPublic={usingPublicInvite}
													publicAvailable={Boolean(publicUrl)}
													embedded
													onshare={() => void shareInviteAction()}
													ontoggle={() => (showLanInvite = !showLanInvite)}
												/>
											</div>
										{/if}

										<div
											class="flex flex-wrap items-center justify-between gap-2 rounded-2xl border border-white/[0.06] bg-white/[0.025] px-3 py-2.5"
										>
											<p class="text-[11px] leading-relaxed text-white/50">
												Start, restart, stop, tunnel status and host access controls live in
												Settings.
											</p>
											<button
												type="button"
												class={buttonClass('secondary', 'xs')}
												onclick={openRuntimeSettings}
												title="Open party runtime controls in Settings"
											>
												<Power class="h-3.5 w-3.5" />
												Runtime settings
											</button>
										</div>

										<!-- TV screen -->
										<section
											aria-labelledby="share-tv-title"
											class="panel rounded-3xl p-3.5 sm:rounded-[28px] sm:p-5 lg:p-6 {shareMobileTab ===
											'tv'
												? ''
												: 'hidden sm:block'}"
										>
											<div class="flex flex-wrap items-start justify-between gap-2.5 sm:gap-3">
												<div>
													<p class={EYEBROW}>TV screen</p>
													<h2
														id="share-tv-title"
														class="mt-0.5 text-lg font-extrabold tracking-tight text-white sm:mt-1 sm:text-xl"
													>
														Party screen
													</h2>
												</div>
												{#if canOpenPartyScreenWindow}
													<button
														type="button"
														class={buttonClass('secondary', 'sm')}
														onclick={() => void openKiosk()}
														disabled={!guestInfo}
														title="Open the read-only party screen in a second window"
													>
														<Monitor class="h-4 w-4" />
														Open party screen window
													</button>
												{/if}
											</div>
											<p class="mt-1.5 text-xs leading-relaxed text-white/50 sm:hidden">
												Show the read-only TV screen on a second display or any TV browser.
											</p>
											<p
												class="mt-2 hidden max-w-2xl text-xs leading-relaxed text-white/50 sm:block"
											>
												Show the read-only TV screen on a second display or any TV browser. The
												read-only
												<code
													class="rounded bg-white/[0.06] px-1 py-0.5 font-mono text-[11px] text-white/70"
												>
													/screen
												</code>
												page can also be opened from the guest join screen (“Show TV screen”) or in any
												browser. The LAN link works for devices on this Wi-Fi; the OpenTunnel link works
												from anywhere while the party is live.
											</p>

											{#if tvLinks.length === 0}
												<div
													class="mt-3 rounded-2xl border border-dashed border-white/10 px-3 py-4 text-center text-xs text-white/45 sm:mt-4 sm:px-4 sm:py-6"
												>
													Start the party to generate the LAN and OpenTunnel TV screen links and QR
													codes.
												</div>
											{:else}
												<div class="mt-3 space-y-2.5 sm:mt-4 sm:space-y-3">
													{#each tvLinks as link (link.key)}
														<div
															class="flex flex-col items-stretch gap-3 rounded-2xl border border-white/[0.07] bg-white/[0.03] p-2.5 sm:flex-row sm:items-center sm:gap-4 sm:p-3.5"
														>
															<div
																class="qr-frame mx-auto w-44 max-w-full shrink-0 rounded-2xl bg-white p-2 shadow-[0_14px_30px_-16px_rgba(0,0,0,0.85)] ring-1 ring-white/20 sm:mx-0 sm:w-48 xl:w-52"
															>
																{#if link.qr}
																	{@html link.qr}
																{:else if link.qrError}
																	<div
																		class="flex aspect-square items-center justify-center rounded-xl bg-rose-50 p-2 text-center text-[10px] leading-snug font-semibold text-rose-700"
																	>
																		QR unavailable
																	</div>
																{:else}
																	<div class="skeleton aspect-square rounded-xl"></div>
																{/if}
															</div>
															<div class="min-w-0 flex-1">
																<div class="flex flex-wrap items-center justify-between gap-2">
																	<p
																		class="flex items-center gap-1.5 text-xs font-semibold text-white/80"
																	>
																		{#if link.key === 'public'}
																			<Globe class="h-3.5 w-3.5 text-sky-200" />
																		{:else}
																			<Wifi class="h-3.5 w-3.5 text-white/45" />
																		{/if}
																		{link.label}
																	</p>
																	<button
																		type="button"
																		class={buttonClass(
																			link.key === 'public' ? 'sky' : 'secondary',
																			'xs'
																		)}
																		onclick={() =>
																			void copyText(
																				link.url,
																				link.key === 'public' ? 'Tunnel TV link' : 'LAN TV link'
																			)}
																		aria-label="Copy {link.label}"
																		title="Copy TV screen link"
																	>
																		<Copy class="h-3 w-3" />
																		Copy
																	</button>
																</div>
																<p
																	class="mt-1.5 font-mono text-[11.5px] leading-relaxed break-all text-white/65 select-all"
																>
																	{link.url}
																</p>
																{#if link.qrError}
																	<p class="mt-1 text-[11px] leading-relaxed text-amber-200/75">
																		QR generation failed: {link.qrError}
																	</p>
																{:else}
																	<p class="mt-1 text-[11px] leading-relaxed text-white/40">
																		{link.key === 'public'
																			? 'Works from any TV browser with internet access.'
																			: 'Works for TVs and browsers on this Wi-Fi.'}
																	</p>
																{/if}
															</div>
														</div>
													{/each}
												</div>
											{/if}
										</section>
									</div>
								</div>
							{:else if workspace === 'salon'}
								<!-- ============================ ROOM ============================ -->
								<div class="mx-auto w-full max-w-[940px] space-y-3 p-3 sm:space-y-5 sm:p-5 lg:p-7">
									<header
										class="flex flex-wrap items-center justify-between gap-2 sm:items-end sm:gap-3"
									>
										<div>
											<p class={EYEBROW}>Room</p>
											<h2
												class="mt-0.5 text-xl font-extrabold tracking-tight text-white sm:mt-1 sm:text-2xl"
											>
												Who's here
											</h2>
											<p class="mt-1 text-xs text-white/50 sm:text-sm">
												{members.length}
												{members.length === 1 ? 'member' : 'members'} ·
												{onlineCount} online
											</p>
										</div>
										<span
											class="inline-flex items-center gap-2 rounded-full border border-white/[0.07] bg-white/[0.04] px-2.5 py-1 text-[11px] font-semibold text-white/60 sm:px-3 sm:py-1.5 sm:text-xs"
										>
											Joining: {policyLabel}
										</span>
									</header>

									{#if pendingJoins.length > 0}
										<section
											aria-label="Pending joins"
											class="rounded-2xl border border-amber-300/20 bg-amber-400/[0.07] p-2.5 sm:p-3.5"
										>
											<div class="flex items-center justify-between gap-2 px-1">
												<p
													class="text-[11px] font-bold tracking-[0.14em] text-amber-100/85 uppercase"
												>
													Pending joins · {pendingJoins.length}
												</p>
												{#if joinPolicy !== 'approval_required'}
													<span class="text-[11px] text-amber-100/55">Waiting for approval</span>
												{/if}
											</div>
											<ul class="mt-2 space-y-1.5">
												{#each pendingJoins as request (request.participant)}
													<li
														class="rise-in flex items-center gap-2.5 rounded-xl bg-black/20 px-2.5 py-2"
													>
														<Avatar name={request.display_name} size="sm" />
														<span
															class="min-w-0 flex-1 truncate text-sm font-semibold text-amber-50"
														>
															{request.display_name}
														</span>
														<div class="flex shrink-0 items-center gap-1.5">
															<button
																type="button"
																class={buttonClass('success', 'xs')}
																onclick={() => approveGuest(request.participant)}
																disabled={actionBusy}
																aria-label="Approve {request.display_name}"
															>
																<Check class="h-3.5 w-3.5" />
																Approve
															</button>
															<button
																type="button"
																class={buttonClass('danger', 'xs')}
																onclick={() => rejectGuest(request.participant)}
																disabled={actionBusy}
																aria-label="Reject {request.display_name}"
															>
																<X class="h-3.5 w-3.5" />
																Reject
															</button>
														</div>
													</li>
												{/each}
											</ul>
										</section>
									{/if}

									<!-- Join policy -->
									<section
										aria-labelledby="salon-policy-title"
										class="panel rounded-3xl p-3.5 sm:rounded-[28px] sm:p-5 lg:p-6"
									>
										<div class="flex items-center gap-2.5 sm:gap-3">
											<span class="{ICON_TILE} text-fuchsia-200">
												<ShieldCheck class="h-5 w-5" />
											</span>
											<div class="min-w-0">
												<h3
													id="salon-policy-title"
													class="text-[15px] font-extrabold tracking-tight text-white sm:text-base"
												>
													Join policy
												</h3>
												<p class="mt-0.5 text-[11px] text-white/45 sm:text-xs">
													Who is allowed to join the party.
												</p>
											</div>
										</div>
										<div
											class="mt-3 grid grid-cols-3 gap-1 rounded-2xl border border-white/[0.07] bg-black/25 p-1 sm:mt-4"
											role="radiogroup"
											aria-label="Who can join"
										>
											{#each POLICIES as option (option.value)}
												<button
													type="button"
													role="radio"
													aria-checked={joinPolicy === option.value}
													class="min-h-10 rounded-xl px-1.5 py-1.5 text-[11px] leading-tight font-semibold transition duration-150 focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-50 sm:px-2 sm:py-2 sm:text-xs {joinPolicy ===
													option.value
														? 'bg-accent-gradient text-white shadow-[0_8px_24px_-10px_rgba(217,70,239,0.8)]'
														: 'text-white/55 hover:bg-white/[0.06] hover:text-white'}"
													disabled={actionBusy}
													onclick={() => {
														if (joinPolicy !== option.value) changePolicy(option.value);
													}}
												>
													{option.label}
												</button>
											{/each}
										</div>
										<p class="mt-2 text-[11px] leading-relaxed text-white/50 sm:mt-2.5 sm:text-xs">
											{policyHint}
										</p>
									</section>

									<!-- Presence & moderation -->
									<section
										aria-labelledby="salon-members-title"
										class="panel rounded-3xl p-3.5 sm:rounded-[28px] sm:p-5 lg:p-6"
									>
										<div class="flex items-center gap-2.5 sm:gap-3">
											<span class="{ICON_TILE} text-violet-200">
												<Users class="h-5 w-5" />
											</span>
											<div class="min-w-0">
												<h3
													id="salon-members-title"
													class="text-[15px] font-extrabold tracking-tight text-white sm:text-base"
												>
													In the room
												</h3>
												<p class="mt-0.5 text-[11px] text-white/45 sm:text-xs">
													Live presence · disconnected guests disappear after 60s.
												</p>
											</div>
										</div>

										{#if presenceRows.length === 0}
											<div
												class="mt-3 rounded-2xl border border-dashed border-white/10 px-3 py-4 text-center sm:mt-4 sm:px-4 sm:py-6"
											>
												<p class="text-sm font-semibold text-white/80">No one in the room yet</p>
												<p class="mt-1 text-xs leading-relaxed text-white/45">
													Share the invite QR from the left sidebar and guests will appear here the
													moment they join.
												</p>
											</div>
										{:else}
											<ul class="mt-3 space-y-1.5 sm:mt-4 sm:space-y-2">
												{#each presenceRows as row (row.member.participant)}
													<li
														class="rise-in flex flex-wrap items-center gap-2.5 rounded-2xl border border-white/[0.05] bg-white/[0.03] px-2.5 py-2 sm:gap-3 sm:px-3.5 sm:py-3"
													>
														<div class="relative shrink-0">
															<Avatar name={row.member.display_name} size="md" />
															<span
																class="absolute -right-0.5 -bottom-0.5 h-2.5 w-2.5 rounded-full border-2 border-[#100c18] {row.online
																	? 'bg-emerald-400'
																	: 'bg-white/25'}"
																aria-hidden="true"
															></span>
														</div>
														<div class="min-w-[120px] flex-1 sm:min-w-[140px]">
															<div class="flex flex-wrap items-center gap-1.5">
																<p class="truncate text-sm font-semibold text-white/90">
																	{row.member.display_name}
																</p>
																{#if row.isHost}
																	<span
																		class="rounded-full border border-fuchsia-300/25 bg-fuchsia-500/10 px-1.5 py-0.5 text-[10px] font-bold tracking-wider text-fuchsia-100 uppercase"
																		aria-label={t('settings.host.badgeAria', {
																			label: hostLabelText
																		})}
																		title={t('settings.host.badgeAria', { label: hostLabelText })}
																	>
																		{hostLabelText}
																	</span>
																{/if}
															</div>
															<div
																class="mt-1 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[11px]"
															>
																<span
																	class="inline-flex items-center gap-1.5 font-medium {row.online
																		? 'text-emerald-200'
																		: 'text-white/40'}"
																>
																	<span
																		class="h-1.5 w-1.5 rounded-full {row.online
																			? 'bg-emerald-400'
																			: 'bg-white/25'}"
																	></span>
																	{row.statusLabel}
																</span>
																<span class="text-white/20">·</span>
																<span class="text-white/40 tabular-nums">
																	{row.member.played_count ?? 0} played
																</span>
																<span class="text-white/20">·</span>
																<span class="text-white/40 tabular-nums">
																	{row.member.pending_count} queued
																</span>
															</div>
														</div>
														{#if !row.isHost}
															<div class="flex shrink-0 items-center gap-1.5">
																<button
																	type="button"
																	class={buttonClass('danger', 'sm', 'px-3')}
																	onclick={() => (confirmKick = row.member)}
																	aria-label="Remove {row.member.display_name}"
																	title="Remove from the party"
																>
																	<UserMinus class="h-3.5 w-3.5" />
																	Remove
																</button>
															</div>
														{/if}
													</li>
												{/each}
											</ul>
										{/if}

										<p
											class="mt-3 rounded-2xl border border-white/[0.06] bg-white/[0.02] px-3 py-2.5 text-[11px] leading-relaxed text-white/45 sm:mt-4 sm:px-3.5 sm:py-3 sm:text-xs"
										>
											<span class="font-semibold text-white/70">Sliding rounds:</span> one title per participant
											per round, ordered by BPM/style compatibility and anchored on the previous round.
											Newcomers join the current round ahead of future rounds.
										</p>
									</section>
								</div>
							{:else if workspace === 'support'}
								{#if SupportPageLazy}
									<SupportPageLazy
										onBack={returnFromFundingWorkspace}
										onOpenContributors={openContributorsWorkspace}
									/>
								{:else}
									<div
										class="mx-auto w-full max-w-[900px] p-3 sm:p-5 lg:p-7"
										role="status"
										aria-live="polite"
									>
										<div
											class="panel flex flex-col items-center justify-center gap-3 rounded-3xl px-4 py-10 text-center"
										>
											{#if supportPageLoadFailed}
												<TriangleExclamationPoint
													class="h-5 w-5 text-rose-200"
													aria-hidden="true"
												/>
												<p class="text-sm font-semibold text-white/85">
													Couldn't load the Support page
												</p>
												<div class="flex flex-wrap justify-center gap-2">
													<button
														type="button"
														class={buttonClass('primary', 'sm')}
														onclick={loadSupportPage}
													>
														Try again
													</button>
													<button
														type="button"
														class={buttonClass('secondary', 'sm')}
														onclick={returnFromFundingWorkspace}
													>
														Back to workspace
													</button>
												</div>
											{:else}
												<LoaderCircle
													class="h-5 w-5 animate-spin text-fuchsia-200"
													aria-hidden="true"
												/>
												<p class="text-sm text-white/65">Loading Support…</p>
											{/if}
										</div>
									</div>
								{/if}
							{:else if workspace === 'contributors'}
								{#if ContributorsPageLazy}
									<ContributorsPageLazy
										onBack={returnFromFundingWorkspace}
										onOpenSupport={openSupportWorkspace}
									/>
								{:else}
									<div
										class="mx-auto w-full max-w-[900px] p-3 sm:p-5 lg:p-7"
										role="status"
										aria-live="polite"
									>
										<div
											class="panel flex flex-col items-center justify-center gap-3 rounded-3xl px-4 py-10 text-center"
										>
											{#if contributorsPageLoadFailed}
												<TriangleExclamationPoint
													class="h-5 w-5 text-rose-200"
													aria-hidden="true"
												/>
												<p class="text-sm font-semibold text-white/85">
													Couldn't load the Contributors page
												</p>
												<div class="flex flex-wrap justify-center gap-2">
													<button
														type="button"
														class={buttonClass('primary', 'sm')}
														onclick={loadContributorsPage}
													>
														Try again
													</button>
													<button
														type="button"
														class={buttonClass('secondary', 'sm')}
														onclick={returnFromFundingWorkspace}
													>
														Back to workspace
													</button>
												</div>
											{:else}
												<LoaderCircle
													class="h-5 w-5 animate-spin text-fuchsia-200"
													aria-hidden="true"
												/>
												<p class="text-sm text-white/65">Loading Contributors…</p>
											{/if}
										</div>
									</div>
								{/if}
							{:else}
								<!-- =========================== SETTINGS =========================== -->
								<div class="mx-auto w-full max-w-[900px] space-y-3 p-3 sm:space-y-5 sm:p-5 lg:p-7">
									<header>
										<p class={EYEBROW}>Settings</p>
										<h2
											class="mt-0.5 text-xl font-extrabold tracking-tight text-white sm:mt-1 sm:text-2xl"
										>
											Settings
										</h2>
										<p class="mt-1 text-xs text-white/50 sm:text-sm">
											Playback, runtime, notifications, audio health and recent activity.
										</p>
									</header>

									<!-- Host identity (spec 022) -->
									<section
										aria-labelledby="settings-host-title"
										class="panel rounded-3xl p-3.5 sm:rounded-[28px] sm:p-5 lg:p-6"
									>
										<div class="flex items-start gap-2.5 sm:gap-3">
											<span class="{ICON_TILE} text-fuchsia-200">
												<UserRound class="h-5 w-5" />
											</span>
											<div class="min-w-0">
												<h3
													id="settings-host-title"
													class="text-[15px] font-extrabold tracking-tight text-white sm:text-base"
												>
													{t('settings.host.title')}
												</h3>
												<p class="mt-0.5 text-[11px] leading-relaxed text-white/45 sm:text-xs">
													{t('settings.host.subtitle')}
												</p>
											</div>
										</div>
										<form
											class="mt-3 space-y-3 sm:mt-4"
											onsubmit={(event) => {
												event.preventDefault();
												void saveHostIdentityAction();
											}}
										>
											<div class="grid gap-3">
												<label class="block min-w-0">
													<span
														class="text-[10px] font-semibold tracking-[0.14em] text-white/40 uppercase"
													>
														{t('settings.host.nameLabel')}
													</span>
													<input
														value={hostNameDraft}
														oninput={(event) => {
															hostNameDraft = (event.currentTarget as HTMLInputElement).value;
															hostIdentityDirty = true;
															hostIdentityError = null;
														}}
														type="text"
														maxlength={HOST_NAME_MAX_CHARS}
														placeholder={t('settings.host.namePlaceholder')}
														autocomplete="off"
														spellcheck="false"
														aria-describedby="settings-host-name-hint"
														class="mt-1 h-11 w-full rounded-2xl border border-white/10 bg-black/25 px-3 text-sm text-white placeholder:text-white/30 focus:border-fuchsia-400/60 focus:ring-2 focus:ring-fuchsia-400/20 focus:outline-none sm:h-10"
													/>
													<span
														id="settings-host-name-hint"
														class="mt-1 block text-[10.5px] leading-relaxed text-white/40"
													>
														{t('settings.host.nameHint')}
													</span>
												</label>
											</div>
											<div
												class="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-white/[0.06] bg-white/[0.02] px-3 py-2.5"
											>
												<div class="flex min-w-0 flex-wrap items-center gap-2">
													<span
														class="text-[10px] font-semibold tracking-[0.14em] text-white/35 uppercase"
													>
														{t('settings.host.preview')}
													</span>
													<span class="truncate text-xs font-semibold text-white/80">
														{hostNameDraft.trim() || hostDisplayName}
													</span>
													<span
														class="inline-flex items-center rounded-full border border-fuchsia-300/25 bg-fuchsia-500/10 px-1.5 py-0.5 text-[10px] font-bold tracking-wider text-fuchsia-100 uppercase"
														aria-label={t('settings.host.badgeAria', { label: 'Host' })}
													>
														Host
													</span>
												</div>
												<button
													type="submit"
													class={buttonClass('primary', 'sm', 'h-11 sm:h-9')}
													disabled={hostIdentityBusy || !hostIdentityDirty}
												>
													{#if hostIdentityBusy}
														<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
														{t('settings.host.saving')}
													{:else}
														<Save class="h-3.5 w-3.5" />
														{t('settings.host.save')}
													{/if}
												</button>
											</div>
											{#if hostIdentityError}
												<p
													role="alert"
													class="rounded-2xl border border-rose-400/25 bg-rose-500/[0.1] px-3 py-2 text-xs leading-relaxed text-rose-100"
												>
													{hostIdentityError}
												</p>
											{/if}
										</form>
									</section>

									<!-- Experimental guest relay (spec 016) -->
									<RelayPanel />

									<!-- Analysis & power policy (spec 022) -->
									<section
										aria-labelledby="settings-analysis-title"
										class="panel rounded-3xl p-3.5 sm:rounded-[28px] sm:p-5 lg:p-6"
									>
										<div class="flex items-start gap-2.5 sm:gap-3">
											<span class="{ICON_TILE} text-amber-200">
												<BatteryCharging class="h-5 w-5" />
											</span>
											<div class="min-w-0">
												<h3
													id="settings-analysis-title"
													class="text-[15px] font-extrabold tracking-tight text-white sm:text-base"
												>
													{t('settings.analysis.title')}
												</h3>
												<p class="mt-0.5 text-[11px] leading-relaxed text-white/45 sm:text-xs">
													{t('settings.analysis.subtitle')}
												</p>
											</div>
										</div>
										<div class="mt-3 space-y-2.5 sm:mt-4">
											<div
												class="flex items-start justify-between gap-3 rounded-2xl border border-white/[0.06] bg-white/[0.02] p-3 sm:p-4"
											>
												<div class="min-w-0">
													<p class="text-sm font-semibold text-white/90">
														{t('settings.analysis.pauseBattery')}
													</p>
													<p class="mt-0.5 text-[11px] leading-relaxed text-white/45 sm:text-xs">
														{t('settings.analysis.pauseBatteryHint')}
													</p>
												</div>
												<button
													type="button"
													role="switch"
													aria-checked={pauseAnalysisOnBattery}
													aria-label={t('settings.analysis.pauseBattery')}
													class="relative h-7 w-12 shrink-0 rounded-full border transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-50 {pauseAnalysisOnBattery
														? 'border-emerald-300/30 bg-emerald-400/30'
														: 'border-white/10 bg-white/[0.06]'}"
													disabled={pauseOnBatteryBusy || !appSettings}
													onclick={togglePauseAnalysisOnBattery}
													title={t('settings.analysis.pauseBattery')}
												>
													<span
														class="absolute top-1/2 h-5 w-5 -translate-y-1/2 rounded-full bg-white shadow transition-all {pauseAnalysisOnBattery
															? 'left-6'
															: 'left-1'}"
													></span>
												</button>
											</div>
											<div
												class="rounded-2xl border border-white/[0.06] bg-white/[0.02] p-3 sm:p-4"
												role="status"
												aria-live="polite"
											>
												<div class="flex flex-wrap items-center justify-between gap-2">
													<p
														class="text-[10px] font-semibold tracking-[0.14em] text-white/40 uppercase"
													>
														{t('settings.analysis.powerStatus')}
													</p>
													{#if powerStatusLoading}
														<LoaderCircle class="h-3.5 w-3.5 animate-spin text-white/45" />
													{:else if powerBatteryLabel}
														<span class="font-mono text-[10.5px] text-white/45 tabular-nums">
															{powerBatteryLabel}
														</span>
													{/if}
												</div>
												<p class="mt-1 text-xs leading-relaxed text-white/70">
													{powerStatusText}
												</p>
												<div class="mt-2.5 border-t border-white/[0.06] pt-2.5">
													<p class="text-xs font-semibold text-white/80">
														{t('settings.analysis.priorityTitle')}
													</p>
													<p class="mt-0.5 text-[11px] leading-relaxed text-white/45">
														{t('settings.analysis.priorityText')}
													</p>
												</div>
											</div>
										</div>
									</section>

									<!-- Playback volume + Auto-DJ -->
									<section
										aria-labelledby="settings-playback-title"
										class="panel rounded-3xl p-3.5 sm:rounded-[28px] sm:p-5 lg:p-6"
									>
										<div class="flex items-center gap-2.5 sm:gap-3">
											<span class="{ICON_TILE} text-fuchsia-200">
												<Volume2 class="h-5 w-5" />
											</span>
											<div class="min-w-0">
												<h3
													id="settings-playback-title"
													class="text-[15px] font-extrabold tracking-tight text-white sm:text-base"
												>
													Master volume
												</h3>
												<p class="mt-0.5 text-[11px] text-white/45 sm:text-xs">
													Output level for playback — also available in the Now Playing controls.
												</p>
											</div>
										</div>
										<div
											class="mt-3 rounded-2xl border border-white/[0.06] bg-white/[0.03] p-3 sm:mt-4 sm:p-3.5"
										>
											{@render volumeControl('Master volume', true)}
										</div>

										<div
											class="mt-2.5 rounded-2xl border border-white/[0.06] bg-white/[0.02] p-3 sm:mt-3 sm:p-4"
										>
											<div class="flex items-start gap-3">
												<span
													class="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border border-fuchsia-400/20 bg-fuchsia-500/10 text-fuchsia-200"
												>
													<Sparkles class="h-4 w-4" />
												</span>
												<div class="min-w-0">
													<p class="text-sm font-semibold text-white/90">Auto-DJ</p>
													<p
														class="mt-0.5 text-[11px] leading-relaxed text-white/50 sm:mt-1 sm:text-xs"
													>
														Mixes tracks using analyzed BPM, key, energy and vocal cues. Choose a
														profile here, or override the transition manually from Now Playing or Up
														Next.
													</p>
												</div>
											</div>
											<div
												class="mt-2.5 grid grid-cols-3 gap-1 rounded-xl border border-white/[0.07] bg-black/25 p-1 sm:mt-3"
												role="group"
												aria-label="Auto-DJ mode"
											>
												{#each [{ value: 'off', label: 'Off' }, { value: 'smooth', label: 'Smooth' }, { value: 'smart', label: 'Smart' }] as option (option.value)}
													<button
														type="button"
														class="rounded-lg px-2 py-1.5 text-xs font-semibold transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-50 sm:py-2 {(appSettings?.auto_dj_profile ??
															'smart') === option.value
															? 'bg-accent-gradient text-white shadow-[0_8px_24px_-10px_rgba(217,70,239,0.8)]'
															: 'text-white/55 hover:bg-white/[0.06] hover:text-white'}"
														aria-pressed={(appSettings?.auto_dj_profile ?? 'smart') ===
															option.value}
														disabled={settingsBusy}
														onclick={() => void changeAutoDjProfile(option.value as AutoDjProfile)}
													>
														{option.label}
													</button>
												{/each}
											</div>
											<p class="mt-2 text-[11px] leading-relaxed text-white/45">
												{#if appSettings?.auto_dj_profile === 'off'}
													Off: Auto-DJ disabled — tracks play in full with standard fades.
												{:else if appSettings?.auto_dj_profile === 'smooth'}
													Smooth: beat-aligned fades and crossfades only, without filter, bass-swap
													or outro effects.
												{:else}
													Smart: full transition panel — long blend near-identical BPM, bass swap,
													filter fade, echo out and downbeat cut — chosen only when analysis, vocal,
													key and BPM compatibility allow. No time-stretch; the mix can be changed
													manually from Now Playing or Up Next.
												{/if}
											</p>
											<div
												class="mt-3 flex items-center justify-between gap-3 border-t border-white/[0.06] pt-2.5 sm:pt-3"
											>
												<div class="min-w-0">
													<p class="text-xs font-semibold text-white/85">ReccoBeats enrichment</p>
													<p class="mt-0.5 text-[11px] leading-relaxed text-white/45">
														Keyless catalogue lookup for BPM, energy and style metadata. Cached and
														failure-tolerant; local analysis remains authoritative.
													</p>
												</div>
												<button
													type="button"
													role="switch"
													aria-checked={appSettings?.reccobeats_enabled ?? true}
													aria-label="ReccoBeats enrichment"
													class="relative h-7 w-12 shrink-0 rounded-full border transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-50 {(appSettings?.reccobeats_enabled ??
													true)
														? 'border-emerald-300/30 bg-emerald-400/30'
														: 'border-white/10 bg-white/[0.06]'}"
													disabled={settingsBusy || !appSettings}
													onclick={() => void toggleReccoBeats()}
													title="Enable or disable ReccoBeats catalogue enrichment"
												>
													<span
														class="absolute top-1/2 h-5 w-5 -translate-y-1/2 rounded-full bg-white shadow transition-all {(appSettings?.reccobeats_enabled ??
														true)
															? 'left-6'
															: 'left-1'}"
													></span>
												</button>
											</div>
										</div>
										<div
											class="mt-2.5 rounded-2xl border border-white/[0.06] bg-white/[0.02] p-3 sm:mt-3 sm:p-4"
										>
											<div class="flex flex-wrap items-center justify-between gap-3">
												<div class="min-w-0">
													<p class="text-sm font-semibold text-white/90">Search duration filter</p>
													<p
														class="mt-0.5 text-[11px] leading-relaxed text-white/50 sm:mt-1 sm:text-xs"
													>
														Hide search results that are {normalizedSearchDurationMinutes} min or longer,
														plus results with unknown duration (lives). Applies to Master and guest searches.
														Default: on, 8 min.
													</p>
												</div>
												<div class="flex shrink-0 items-center gap-2.5">
													<label class="inline-flex items-center gap-1.5 text-xs text-white/60">
														<input
															type="number"
															min="1"
															max={MAX_SEARCH_DURATION_MINUTES}
															step="1"
															class="w-16 rounded-lg border border-white/10 bg-black/30 px-2 py-1.5 text-center font-mono text-xs text-white outline-none focus:border-fuchsia-300/60 disabled:opacity-40"
															value={normalizedSearchDurationMinutes}
															disabled={settingsBusy ||
																!appSettings ||
																!searchDurationFilterEnabled}
															onchange={changeSearchDurationFilterMinutes}
															aria-label="Maximum search result duration in minutes"
														/>
														<span>min</span>
													</label>
													<button
														type="button"
														role="switch"
														aria-checked={searchDurationFilterEnabled}
														aria-label="Search duration filter"
														class="relative h-7 w-12 shrink-0 rounded-full border transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-50 {searchDurationFilterEnabled
															? 'border-emerald-300/30 bg-emerald-400/30'
															: 'border-white/10 bg-white/[0.06]'}"
														disabled={settingsBusy || !appSettings}
														onclick={toggleSearchDurationFilter}
														title="Enable or disable the search duration filter"
													>
														<span
															class="absolute top-1/2 h-5 w-5 -translate-y-1/2 rounded-full bg-white shadow transition-all {searchDurationFilterEnabled
																? 'left-6'
																: 'left-1'}"
														></span>
													</button>
												</div>
											</div>
										</div>
									</section>

									<!-- Notification preferences -->
									<section
										aria-labelledby="settings-notifications-title"
										class="panel rounded-3xl p-3.5 sm:rounded-[28px] sm:p-5 lg:p-6"
									>
										<div class="flex items-center gap-2.5 sm:gap-3">
											<span class="{ICON_TILE} text-fuchsia-200">
												{#if notificationPreferences.master_muted}
													<BellOff class="h-5 w-5" />
												{:else}
													<Bell class="h-5 w-5" />
												{/if}
											</span>
											<div class="min-w-0">
												<h3
													id="settings-notifications-title"
													class="text-[15px] font-extrabold tracking-tight text-white sm:text-base"
												>
													Notifications
												</h3>
												<p class="mt-0.5 text-[11px] text-white/45 sm:text-xs">
													Choose which events can toast. Only concise actionable notices show
													toasts; full history stays in the notification center.
												</p>
											</div>
										</div>
										<div class="mt-3 space-y-2 sm:mt-4">
											<div
												class="rounded-2xl border border-white/[0.06] bg-white/[0.02] p-3 sm:p-4"
											>
												<div class="flex items-center justify-between gap-3">
													<div class="min-w-0">
														<p class="text-sm font-semibold text-white/90">Do not disturb</p>
														<p class="mt-0.5 text-[11px] leading-relaxed text-white/50 sm:text-xs">
															Mutes every notification toast. Events are still recorded in the
															notification center with a muted indicator.
														</p>
													</div>
													<button
														type="button"
														role="switch"
														aria-checked={notificationPreferences.master_muted}
														aria-label="Do not disturb — mute all notification toasts"
														class="relative h-7 w-12 shrink-0 rounded-full border transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-50 {notificationPreferences.master_muted
															? 'border-amber-300/30 bg-amber-400/30'
															: 'border-white/10 bg-white/[0.06]'}"
														disabled={settingsBusy || !appSettings}
														onclick={() =>
															void updateNotificationPreferences({
																master_muted: !notificationPreferences.master_muted
															})}
														title="Mute or unmute all notification toasts"
													>
														<span
															class="absolute top-1/2 h-5 w-5 -translate-y-1/2 rounded-full bg-white shadow transition-all {notificationPreferences.master_muted
																? 'left-6'
																: 'left-1'}"
														></span>
													</button>
												</div>
											</div>
											<div
												class="rounded-2xl border border-white/[0.06] bg-white/[0.02] p-3 sm:p-4"
											>
												<p
													class="text-[11px] font-semibold tracking-[0.12em] text-white/40 uppercase"
												>
													Categories
												</p>
												<p class="mt-1 text-[11px] leading-relaxed text-white/45 sm:text-xs">
													Muted categories stay in history and never toast.
													{#if notificationPreferences.master_muted}
														<span class="text-amber-200/80">
															Do not disturb currently mutes all toasts.
														</span>
													{/if}
												</p>
												<div class="mt-3 space-y-2.5">
													{#each NOTIFICATION_CATEGORY_OPTIONS as option (option.key)}
														<div
															class="flex items-center justify-between gap-3 border-t border-white/[0.05] pt-2.5 first:border-t-0 first:pt-0"
														>
															<div class="min-w-0">
																<p class="text-xs font-semibold text-white/85 sm:text-sm">
																	{option.label}
																</p>
																<p class="mt-0.5 text-[11px] leading-relaxed text-white/45">
																	{option.description}
																</p>
															</div>
															<button
																type="button"
																role="switch"
																aria-checked={notificationPreferences[option.key]}
																aria-label={option.label}
																class="relative h-7 w-12 shrink-0 rounded-full border transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-50 {notificationPreferences[
																	option.key
																]
																	? 'border-emerald-300/30 bg-emerald-400/30'
																	: 'border-white/10 bg-white/[0.06]'}"
																disabled={settingsBusy || !appSettings}
																onclick={() => toggleNotificationCategory(option.key)}
																title="Enable or mute {option.label} notification toasts"
															>
																<span
																	class="absolute top-1/2 h-5 w-5 -translate-y-1/2 rounded-full bg-white shadow transition-all {notificationPreferences[
																		option.key
																	]
																		? 'left-6'
																		: 'left-1'}"
																></span>
															</button>
														</div>
													{/each}
												</div>
											</div>
										</div>
									</section>

									<!-- Automatic queue fill (spec 022/026) -->
									<section
										aria-labelledby="settings-autofill-title"
										class="panel rounded-3xl p-3.5 sm:rounded-[28px] sm:p-5 lg:p-6"
									>
										<div class="flex items-start gap-2.5 sm:gap-3">
											<span class="{ICON_TILE} text-sky-200">
												<WandSparkles class="h-5 w-5" />
											</span>
											<div class="min-w-0">
												<h3
													id="settings-autofill-title"
													class="text-[15px] font-extrabold tracking-tight text-white sm:text-base"
												>
													{t('settings.autofill.title')}
												</h3>
												<p class="mt-0.5 text-[11px] leading-relaxed text-white/45 sm:text-xs">
													{t('settings.autofill.subtitle')}
												</p>
											</div>
										</div>
										<div class="mt-3 space-y-2.5 sm:mt-4">
											<div
												class="flex items-start justify-between gap-3 rounded-2xl border border-white/[0.06] bg-white/[0.02] p-3 sm:p-4"
											>
												<div class="min-w-0">
													<p class="text-sm font-semibold text-white/90">
														{t('settings.autofill.toggle')}
													</p>
													<p class="mt-0.5 text-[11px] leading-relaxed text-white/45 sm:text-xs">
														{t('settings.autofill.toggleHint')}
													</p>
												</div>
												<button
													type="button"
													role="switch"
													aria-checked={autoFillEnabled}
													aria-label={t('settings.autofill.toggle')}
													class="relative h-7 w-12 shrink-0 rounded-full border transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-50 {autoFillEnabled
														? 'border-emerald-300/30 bg-emerald-400/30'
														: 'border-white/10 bg-white/[0.06]'}"
													disabled={autoFillBusy || !appSettings}
													onclick={() => void toggleAutoFillEnabledAction()}
													title={t('settings.autofill.toggle')}
												>
													<span
														class="absolute top-1/2 h-5 w-5 -translate-y-1/2 rounded-full bg-white shadow transition-all {autoFillEnabled
															? 'left-6'
															: 'left-1'}"
													></span>
												</button>
											</div>
											<div
												class="rounded-2xl border border-white/[0.06] bg-white/[0.02] p-3 sm:p-4"
											>
												<p class="text-[11px] leading-relaxed text-white/45">
													{t('settings.autofill.limits')}
												</p>
												<div
													class="mt-2 flex flex-wrap items-center gap-2 border-t border-white/[0.06] pt-2.5"
													role="status"
													aria-live="polite"
												>
													<span
														class="text-[10px] font-semibold tracking-[0.14em] text-white/35 uppercase"
													>
														{t('settings.autofill.statusTitle')}
													</span>
													<span class="text-xs font-medium text-white/75">
														{autoFillStatusText}
													</span>
													{#if autoFillPending || current?.auto_filled}
														<span
															class="inline-flex items-center gap-1 rounded-full border border-sky-300/20 bg-sky-500/10 px-2 py-0.5 text-[10px] font-semibold text-sky-100"
														>
															<WandSparkles class="h-2.5 w-2.5" />
															{t('queue.autoFilledBadge')}
														</span>
													{/if}
												</div>
												<button
													type="button"
													class={buttonClass('secondary', 'sm', 'mt-2.5')}
													disabled={autoFillRequestBusy ||
														Boolean(current) ||
														pendingProposals.length > 0 ||
														!autoFillEnabled}
													title={current || pendingProposals.length > 0
														? t('queue.addAutomaticallyUnavailable')
														: !autoFillEnabled
															? t('queue.autoFillDisabledTitle')
															: t('settings.autofill.addNow')}
													onclick={() => void requestAutoFillAction()}
												>
													{#if autoFillRequestBusy}
														<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
														{t('queue.addAutomaticallyBusy')}
													{:else}
														<WandSparkles class="h-3.5 w-3.5" />
														{t('settings.autofill.addNow')}
													{/if}
												</button>
											</div>
										</div>
									</section>

									<!-- Support & reminders (spec 025) -->
									<section
										aria-labelledby="settings-support-title"
										class="panel rounded-3xl p-3.5 sm:rounded-[28px] sm:p-5 lg:p-6"
									>
										<div class="flex items-start gap-2.5 sm:gap-3">
											<span class="{ICON_TILE} text-fuchsia-200">
												<HandHeart class="h-5 w-5" />
											</span>
											<div class="min-w-0">
												<h3
													id="settings-support-title"
													class="text-[15px] font-extrabold tracking-tight text-white sm:text-base"
												>
													{t('settings.support.title')}
												</h3>
												<p class="mt-0.5 text-[11px] leading-relaxed text-white/45 sm:text-xs">
													{t('settings.support.subtitle')}
												</p>
											</div>
										</div>

										<div class="mt-3 grid gap-2 sm:mt-4 sm:grid-cols-2">
											<button
												type="button"
												class="flex w-full items-start justify-between gap-3 rounded-2xl border border-white/[0.07] bg-white/[0.03] p-3 text-left transition hover:border-white/15 hover:bg-white/[0.06] focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none sm:p-4"
												onclick={openSupportWorkspace}
											>
												<span class="min-w-0">
													<span class="block text-sm font-semibold text-white/90">
														{t('settings.support.openSupport')}
													</span>
													<span class="mt-0.5 block text-[11px] leading-relaxed text-white/45">
														{t('settings.support.openSupportHint')}
													</span>
												</span>
												<ExternalLink
													class="mt-0.5 h-4 w-4 shrink-0 text-white/35"
													aria-hidden="true"
												/>
											</button>
											<button
												type="button"
												class="flex w-full items-start justify-between gap-3 rounded-2xl border border-white/[0.07] bg-white/[0.03] p-3 text-left transition hover:border-white/15 hover:bg-white/[0.06] focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none sm:p-4"
												onclick={openContributorsWorkspace}
											>
												<span class="min-w-0">
													<span class="block text-sm font-semibold text-white/90">
														{t('settings.support.openContributors')}
													</span>
													<span class="mt-0.5 block text-[11px] leading-relaxed text-white/45">
														{t('settings.support.openContributorsHint')}
													</span>
												</span>
												<ExternalLink
													class="mt-0.5 h-4 w-4 shrink-0 text-white/35"
													aria-hidden="true"
												/>
											</button>
										</div>

										<div
											class="mt-2.5 rounded-2xl border border-white/[0.06] bg-white/[0.02] p-3 sm:mt-3 sm:p-4"
										>
											<div class="flex items-start gap-2.5">
												<span
													class="flex h-8 w-8 shrink-0 items-center justify-center rounded-xl border border-fuchsia-300/20 bg-fuchsia-500/10 text-fuchsia-100"
												>
													<Heart class="h-4 w-4" aria-hidden="true" />
												</span>
												<div class="min-w-0">
													<p class="text-sm font-semibold text-white/90">
														{t('settings.support.remindersTitle')}
													</p>
													<p class="mt-0.5 text-[11px] leading-relaxed text-white/45 sm:text-xs">
														{t('settings.support.remindersHint')}
													</p>
												</div>
											</div>

											<div
												class="mt-3 flex items-center justify-between gap-3 border-t border-white/[0.06] pt-2.5"
											>
												<div class="min-w-0">
													<p class="text-xs font-semibold text-white/85">
														{t('settings.support.optOutToggle')}
													</p>
													<p class="mt-0.5 text-[10.5px] leading-relaxed text-white/40">
														{t('settings.support.optOutHint')}
													</p>
												</div>
												<button
													type="button"
													role="switch"
													aria-checked={supportOptOut}
													aria-label={t('settings.support.optOutToggle')}
													class="relative h-7 w-12 shrink-0 rounded-full border transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-50 {supportOptOut
														? 'border-emerald-300/30 bg-emerald-400/30'
														: 'border-white/10 bg-white/[0.06]'}"
													disabled={supportOptOutBusy || !supportRemindersAvailable}
													onclick={() => void updateSupportOptOut(!supportOptOut)}
													title={t('settings.support.optOutToggle')}
												>
													<span
														class="absolute top-1/2 h-5 w-5 -translate-y-1/2 rounded-full bg-white shadow transition-all {supportOptOut
															? 'left-6'
															: 'left-1'}"
													></span>
												</button>
											</div>

											<div
												class="mt-2.5 flex items-start gap-2 border-t border-white/[0.06] pt-2.5"
											>
												<ShieldCheck
													class="mt-0.5 h-3.5 w-3.5 shrink-0 text-emerald-200/70"
													aria-hidden="true"
												/>
												<div class="min-w-0">
													<p
														class="text-xs font-medium text-white/75"
														role="status"
														aria-live="polite"
													>
														{supportReminderStatusText}
													</p>
													<p class="mt-0.5 text-[10.5px] leading-relaxed text-white/40">
														{t('settings.support.privacyNote')}
													</p>
												</div>
											</div>
											{#if supportOptOutError}
												<p role="alert" class="mt-2 text-[11px] leading-relaxed text-rose-100/80">
													{supportOptOutError}
												</p>
											{/if}
										</div>
									</section>

									<!-- Storage, cache and data export/import (spec 022) -->
									<section
										aria-labelledby="settings-storage-title"
										class="panel rounded-3xl p-3.5 sm:rounded-[28px] sm:p-5 lg:p-6"
									>
										<div class="flex flex-wrap items-start justify-between gap-3">
											<div class="flex min-w-0 items-start gap-2.5 sm:gap-3">
												<span class="{ICON_TILE} text-emerald-200">
													<Database class="h-5 w-5" />
												</span>
												<div class="min-w-0">
													<h3
														id="settings-storage-title"
														class="text-[15px] font-extrabold tracking-tight text-white sm:text-base"
													>
														{t('settings.storage.title')}
													</h3>
													<p class="mt-0.5 text-[11px] leading-relaxed text-white/45 sm:text-xs">
														{t('settings.storage.subtitle')}
													</p>
												</div>
											</div>
											<button
												type="button"
												class={buttonClass('secondary', 'sm', 'h-10 shrink-0')}
												onclick={() => void loadStorageStats()}
												disabled={storageLoading || storageSupported === false}
												title={t('settings.storage.refresh')}
											>
												{#if storageLoading}
													<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
													{t('settings.storage.refreshing')}
												{:else}
													<RefreshCw class="h-3.5 w-3.5" />
													{t('settings.storage.refresh')}
												{/if}
											</button>
										</div>

										{#if storageSupported === false}
											<p
												class="mt-3 rounded-2xl border border-white/[0.06] bg-white/[0.02] px-3 py-3 text-xs leading-relaxed text-white/50 sm:mt-4"
											>
												{t('settings.storage.unavailable')}
											</p>
										{:else}
											{#if storageError}
												<div
													role="alert"
													class="mt-3 flex flex-wrap items-center justify-between gap-2 rounded-2xl border border-rose-400/25 bg-rose-500/[0.1] px-3 py-2.5 text-xs leading-relaxed text-rose-100 sm:mt-4"
												>
													<span class="min-w-0 flex-1">
														{t('settings.storage.error')} · {storageError}
													</span>
													<button
														type="button"
														class={buttonClass('secondary', 'xs')}
														onclick={() => void loadStorageStats()}
													>
														{t('sounds.retry')}
													</button>
												</div>
											{/if}
											{#if storageStats}
												<div
													class="mt-3 rounded-2xl border border-white/[0.06] bg-white/[0.02] p-3 sm:mt-4 sm:p-4"
												>
													<p
														class="text-[10px] font-semibold tracking-[0.14em] text-white/40 uppercase"
													>
														{t('settings.storage.breakdown')}
													</p>
													<dl class="mt-2 divide-y divide-white/[0.05]">
														<div class="flex items-center justify-between gap-3 py-2">
															<dt class="text-xs font-semibold text-white/80">
																{t('settings.storage.total')}
															</dt>
															<dd
																class="font-mono text-xs font-semibold text-white/90 tabular-nums"
															>
																{formatByteSize(storageStats.totalBytes, '0 B')}
															</dd>
														</div>
														{#if storageStats.freeBytes != null}
															<div class="flex items-center justify-between gap-3 py-2">
																<dt class="text-xs text-white/55">
																	{t('settings.storage.free')}
																</dt>
																<dd class="font-mono text-xs text-white/70 tabular-nums">
																	{formatByteSize(storageStats.freeBytes, '—')}
																</dd>
															</div>
														{/if}
														{#each storageStats.categories as category (category.key)}
															<div class="flex items-start justify-between gap-3 py-2">
																<dt class="min-w-0">
																	<span class="block text-xs text-white/70">
																		{category.label}
																	</span>
																	{#if category.detail}
																		<span class="mt-0.5 block text-[10px] text-white/35">
																			{category.detail}
																		</span>
																	{/if}
																</dt>
																<dd class="shrink-0 font-mono text-xs text-white/70 tabular-nums">
																	{formatByteSize(category.bytes, '0 B')}
																</dd>
															</div>
														{/each}
													</dl>
												</div>

												<div
													class="mt-3 rounded-2xl border border-white/[0.06] bg-white/[0.02] p-3 sm:p-4"
												>
													<div class="flex items-start gap-2.5">
														<span
															class="flex h-8 w-8 shrink-0 items-center justify-center rounded-xl border border-amber-300/20 bg-amber-400/10 text-amber-100"
														>
															<Eraser class="h-4 w-4" />
														</span>
														<div class="min-w-0">
															<p class="text-sm font-semibold text-white/90">
																{t('settings.storage.clearTitle')}
															</p>
															<p class="mt-0.5 text-[11px] leading-relaxed text-white/45">
																{t('settings.storage.clearHint')}
															</p>
														</div>
													</div>
													<div class="mt-3 grid gap-2 sm:grid-cols-2">
														{#each CACHE_CLEAR_SCOPES as scope (scope)}
															<button
																type="button"
																class="flex w-full items-start justify-between gap-2 rounded-2xl border border-white/[0.07] bg-white/[0.03] px-3 py-2.5 text-left transition hover:border-white/15 hover:bg-white/[0.06] focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-45"
																onclick={() => openClearCacheConfirm(scope)}
																disabled={storageClearBusy !== null ||
																	storageExportBusy ||
																	storageImportBusy}
															>
																<span class="min-w-0">
																	<span class="block text-xs font-semibold text-white/85">
																		{t(CACHE_SCOPE_LABEL_KEYS[scope])}
																	</span>
																	<span
																		class="mt-0.5 block text-[10.5px] leading-relaxed text-white/40"
																	>
																		{t(CACHE_SCOPE_HINT_KEYS[scope])}
																	</span>
																</span>
																{#if storageClearBusy === scope}
																	<LoaderCircle
																		class="mt-0.5 h-3.5 w-3.5 shrink-0 animate-spin text-amber-200"
																	/>
																{:else}
																	<Eraser class="mt-0.5 h-3.5 w-3.5 shrink-0 text-white/35" />
																{/if}
															</button>
														{/each}
													</div>
												</div>

												<div class="mt-3 grid gap-2.5 sm:grid-cols-2">
													<div
														class="rounded-2xl border border-white/[0.06] bg-white/[0.02] p-3 sm:p-4"
													>
														<div class="flex items-start gap-2.5">
															<span
																class="flex h-8 w-8 shrink-0 items-center justify-center rounded-xl border border-sky-300/20 bg-sky-500/10 text-sky-100"
															>
																<FileDown class="h-4 w-4" />
															</span>
															<div class="min-w-0">
																<p class="text-sm font-semibold text-white/90">
																	{t('settings.storage.exportTitle')}
																</p>
																<p class="mt-0.5 text-[11px] leading-relaxed text-white/45">
																	{t('settings.storage.exportHint')}
																</p>
															</div>
														</div>
														<label
															class="mt-3 flex items-start gap-2 text-[11px] leading-relaxed text-white/55"
														>
															<input
																type="checkbox"
																class="mt-0.5 h-4 w-4 shrink-0 accent-fuchsia-500"
																checked={storageExportIncludePaths}
																disabled={storageExportBusy || storageImportBusy}
																onchange={(event) => {
																	storageExportIncludePaths = (
																		event.currentTarget as HTMLInputElement
																	).checked;
																}}
															/>
															<span>
																<span class="block font-semibold text-white/75">
																	{t('settings.storage.includePaths')}
																</span>
																{t('settings.storage.includePathsHint')}
															</span>
														</label>
														<button
															type="button"
															class={buttonClass('secondary', 'sm', 'mt-3 h-11 w-full sm:h-9')}
															onclick={() => void exportLibraryAction()}
															disabled={storageExportBusy || storageImportBusy}
														>
															{#if storageExportBusy}
																<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
																{t('settings.storage.exporting')}
															{:else}
																<FileDown class="h-3.5 w-3.5" />
																{t('settings.storage.exportAction')}
															{/if}
														</button>
													</div>
													<div
														class="rounded-2xl border border-white/[0.06] bg-white/[0.02] p-3 sm:p-4"
													>
														<div class="flex items-start gap-2.5">
															<span
																class="flex h-8 w-8 shrink-0 items-center justify-center rounded-xl border border-fuchsia-300/20 bg-fuchsia-500/10 text-fuchsia-100"
															>
																<FileUp class="h-4 w-4" />
															</span>
															<div class="min-w-0">
																<p class="text-sm font-semibold text-white/90">
																	{t('settings.storage.importTitle')}
																</p>
																<p class="mt-0.5 text-[11px] leading-relaxed text-white/45">
																	{t('settings.storage.importHint')}
																</p>
															</div>
														</div>
														<div class="mt-3 flex flex-wrap items-center gap-2">
															<button
																type="button"
																class={buttonClass('secondary', 'sm', 'h-11 flex-1 sm:h-9')}
																onclick={() => openImportConfirm('merge')}
																disabled={storageImportBusy || storageExportBusy}
															>
																{#if storageImportBusy}
																	<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
																	{t('settings.storage.importing')}
																{:else}
																	<FileUp class="h-3.5 w-3.5" />
																	{t('settings.storage.importMerge')}
																{/if}
															</button>
															<button
																type="button"
																class={buttonClass('danger', 'sm', 'h-11 flex-1 sm:h-9')}
																onclick={() => openImportConfirm('replace')}
																disabled={storageImportBusy || storageExportBusy}
															>
																<FileUp class="h-3.5 w-3.5" />
																{t('settings.storage.importReplace')}
															</button>
														</div>
													</div>
												</div>
											{:else if storageLoading}
												<div
													class="mt-3 space-y-2 rounded-2xl border border-white/[0.06] bg-white/[0.02] p-3 sm:mt-4 sm:p-4"
													aria-busy="true"
													aria-label={t('settings.storage.loading')}
												>
													<p class="text-xs text-white/45">{t('settings.storage.loading')}</p>
													<div class="skeleton h-4 w-2/3 rounded-full"></div>
													<div class="skeleton h-4 w-1/2 rounded-full"></div>
												</div>
											{:else}
												<div
													class="mt-3 rounded-2xl border border-white/[0.06] bg-white/[0.02] p-3 sm:mt-4 sm:p-4"
												>
													<p class="text-xs leading-relaxed text-white/45">
														{t('settings.storage.loading')}
													</p>
												</div>
											{/if}
										{/if}
									</section>

									<!-- Party runtime (moved from Share) -->
									<details
										bind:open={runtimeOpen}
										bind:this={runtimePanelEl}
										class="panel group rounded-3xl sm:rounded-[28px]"
										aria-labelledby="settings-runtime-title"
									>
										<summary
											class="flex cursor-pointer list-none items-center gap-2.5 rounded-3xl p-3.5 pb-2.5 select-none sm:gap-3 sm:rounded-[28px] sm:p-5 sm:pb-3 lg:px-6 lg:pt-6 lg:pb-4 [&::-webkit-details-marker]:hidden"
											aria-expanded={runtimeOpen}
											aria-controls="settings-runtime-body"
										>
											<span class="{ICON_TILE} text-amber-200">
												<Power class="h-5 w-5" />
											</span>
											<div class="min-w-0 flex-1">
												<h3
													id="settings-runtime-title"
													class="text-[15px] font-extrabold tracking-tight text-white sm:text-base"
												>
													Party runtime
												</h3>
												<p class="mt-0.5 text-[11px] text-white/45 sm:text-xs">
													Start, restart or stop the guest server, tunnel and invite access.
												</p>
											</div>
											<span
												class="inline-flex h-6 shrink-0 items-center gap-1.5 rounded-full border px-2 text-[10px] font-semibold sm:h-7 sm:gap-2 sm:px-2.5 sm:text-[11px] {liveState ===
												'live'
													? 'border-emerald-400/25 bg-emerald-500/10 text-emerald-100'
													: liveState === 'starting'
														? 'border-amber-300/25 bg-amber-400/10 text-amber-100'
														: 'border-white/[0.08] bg-white/[0.04] text-white/55'}"
											>
												{#if liveState === 'live'}
													<span class="live-dot h-1.5 w-1.5 rounded-full bg-emerald-400"></span>
													Live
												{:else if liveState === 'starting'}
													<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
													Starting…
												{:else}
													<span class="h-1.5 w-1.5 rounded-full bg-white/30"></span>
													Offline
												{/if}
											</span>
											<ChevronDown
												class="h-4 w-4 shrink-0 text-white/40 transition {runtimeOpen
													? 'rotate-180'
													: ''}"
											/>
										</summary>
										<div
											id="settings-runtime-body"
											class="space-y-3 px-3.5 pb-3.5 sm:px-5 sm:pb-5 lg:px-6 lg:pb-6"
										>
											<p class="text-[11px] leading-relaxed text-white/50 sm:text-xs">
												Starting the party opens the local guest server, mDNS address and the
												OpenTunnel internet route together. Stopping closes guest access.
											</p>
											{@render runtimePanelContent()}
										</div>
									</details>

									<!-- Audio diagnostics: collapsible on mobile, open by default on desktop -->
									<details
										bind:open={audioOpen}
										class="panel group rounded-3xl sm:rounded-[28px]"
										aria-labelledby="settings-audio-title"
									>
										<summary
											class="flex cursor-pointer list-none items-center gap-2.5 rounded-3xl p-3.5 pb-2.5 select-none sm:gap-3 sm:rounded-[28px] sm:p-5 sm:pb-3 lg:px-6 lg:pt-6 lg:pb-4 [&::-webkit-details-marker]:hidden"
											aria-expanded={audioOpen}
											aria-controls="settings-audio-body"
										>
											<span class="{ICON_TILE} text-sky-200">
												<Activity class="h-5 w-5" />
											</span>
											<div class="min-w-0 flex-1">
												<h3
													id="settings-audio-title"
													class="text-[15px] font-extrabold tracking-tight text-white sm:text-base"
												>
													Audio diagnostics
												</h3>
												<p class="mt-0.5 text-[11px] text-white/45 sm:text-xs">
													Live state of the playback engine.
												</p>
											</div>
											<ChevronDown
												class="h-4 w-4 shrink-0 text-white/40 transition {audioOpen
													? 'rotate-180'
													: ''}"
											/>
										</summary>
										<div
											id="settings-audio-body"
											class="px-3.5 pb-3.5 sm:px-5 sm:pb-5 lg:px-6 lg:pb-6"
										>
											<dl class="grid grid-cols-2 gap-2 sm:gap-2.5 xl:grid-cols-4">
												<div
													class="rounded-2xl border border-white/[0.06] bg-white/[0.03] px-3 py-2.5 sm:px-3.5 sm:py-3"
												>
													<dt
														class="text-[10px] font-semibold tracking-[0.14em] text-white/40 uppercase"
													>
														Audio state
													</dt>
													<dd class="mt-0.5 text-sm font-semibold text-white/85 sm:mt-1">
														{#if audioState === 'playing'}
															Playing
														{:else if audioState === 'paused'}
															Paused
														{:else if audioState === 'loading'}
															Preparing
														{:else}
															Idle
														{/if}
													</dd>
												</div>
												<div
													class="rounded-2xl border border-white/[0.06] bg-white/[0.03] px-3 py-2.5 sm:px-3.5 sm:py-3"
												>
													<dt
														class="text-[10px] font-semibold tracking-[0.14em] text-white/40 uppercase"
													>
														Position
													</dt>
													<dd class="mt-0.5 font-mono text-sm text-white/85 tabular-nums sm:mt-1">
														{formatDuration(elapsed ?? playback?.position_secs ?? null)}
													</dd>
												</div>
												<div
													class="rounded-2xl border border-white/[0.06] bg-white/[0.03] px-3 py-2.5 sm:px-3.5 sm:py-3"
												>
													<dt
														class="text-[10px] font-semibold tracking-[0.14em] text-white/40 uppercase"
													>
														Duration
													</dt>
													<dd class="mt-0.5 font-mono text-sm text-white/85 tabular-nums sm:mt-1">
														{formatDuration(durationSecs)}
													</dd>
												</div>
												<div
													class="rounded-2xl border border-white/[0.06] bg-white/[0.03] px-3 py-2.5 sm:px-3.5 sm:py-3"
												>
													<dt
														class="text-[10px] font-semibold tracking-[0.14em] text-white/40 uppercase"
													>
														XRUNs
													</dt>
													<dd class="mt-0.5 font-mono text-sm text-white/85 tabular-nums sm:mt-1">
														{playback ? (playback.xruns ?? 0) : '—'}
													</dd>
												</div>
											</dl>
											{#if playback?.preparing}
												<p class="mt-2.5 text-xs leading-relaxed text-white/50 sm:mt-3">
													{preparingLabel}
													{#if playback.prepare_bytes}
														<span class="text-white/30"> · </span>
														{(playback.prepare_bytes / 1_048_576).toFixed(1)} MB downloaded
													{/if}
												</p>
											{/if}
											<p class="mt-2.5 text-xs leading-relaxed text-white/40 sm:mt-3">
												XRUNs count audio underruns and overruns since startup. Current output
												volume:
												<span class="font-mono text-white/70 tabular-nums">
													{Math.round(clamp01(volume) * 100)}%
												</span>
												.
											</p>
										</div>
									</details>

									<!-- System integration -->
									<section
										aria-label="System integration"
										class="panel rounded-3xl p-3.5 sm:rounded-[28px] sm:p-5 lg:p-6"
									>
										<div class="flex items-start gap-2.5 sm:gap-3">
											<span class="{ICON_TILE} text-emerald-200">
												<Radio class="h-5 w-5" />
											</span>
											<div class="min-w-0">
												<p class="text-sm font-semibold text-white/90">
													Media keys / MPRIS enabled when available
												</p>
												<p
													class="mt-0.5 text-[11px] leading-relaxed text-white/50 sm:mt-1 sm:text-xs"
												>
													Hardware media keys and desktop media controls work automatically when the
													operating system supports them.
												</p>
											</div>
										</div>
									</section>

									<!-- Audit activity log: collapsible on mobile, open by default on desktop -->
									<details
										bind:open={auditOpen}
										class="panel group rounded-3xl sm:rounded-[28px]"
										aria-labelledby="settings-audit-title"
									>
										<summary
											class="flex cursor-pointer list-none items-center gap-2.5 rounded-3xl p-3.5 pb-2.5 select-none sm:gap-3 sm:rounded-[28px] sm:p-5 sm:pb-3 lg:px-6 lg:pt-6 lg:pb-4 [&::-webkit-details-marker]:hidden"
											aria-expanded={auditOpen}
											aria-controls="settings-audit-body"
										>
											<span class="{ICON_TILE} text-violet-200">
												<ScrollText class="h-5 w-5" />
											</span>
											<div class="min-w-0 flex-1">
												<h3
													id="settings-audit-title"
													class="text-[15px] font-extrabold tracking-tight text-white sm:text-base"
												>
													Activity log
												</h3>
												<p class="mt-0.5 text-[11px] text-white/45 sm:text-xs">
													Recent party events, newest first.
												</p>
											</div>
											<span
												class="inline-flex h-6 shrink-0 items-center rounded-full border border-white/[0.08] bg-white/[0.04] px-2 text-[10px] font-semibold text-white/55 tabular-nums sm:h-7 sm:px-2.5 sm:text-[11px]"
											>
												{auditEntries.length}
											</span>
											<ChevronDown
												class="h-4 w-4 shrink-0 text-white/40 transition {auditOpen
													? 'rotate-180'
													: ''}"
											/>
										</summary>
										<div
											id="settings-audit-body"
											class="px-3.5 pb-3.5 sm:px-5 sm:pb-5 lg:px-6 lg:pb-6"
										>
											{#if auditEntries.length === 0}
												<div
													class="rounded-2xl border border-dashed border-white/10 px-3 py-4 text-center text-xs text-white/40 sm:px-4 sm:py-5"
												>
													Nothing has happened yet.
												</div>
											{:else}
												<ol
													class="max-h-72 space-y-0.5 overflow-y-auto rounded-2xl border border-white/[0.06] bg-black/20 p-2"
												>
													{#each auditEntries as entry (entry.sequence)}
														<li class="flex items-start gap-2.5 rounded-xl px-2 py-1.5 sm:py-2">
															<span
																class="mt-0.5 w-8 shrink-0 text-right font-mono text-[10px] text-white/25"
															>
																#{entry.sequence}
															</span>
															<span
																class="mt-1.5 h-1.5 w-1.5 shrink-0 rounded-full bg-fuchsia-400/70"
															></span>
															<p class="min-w-0 flex-1 text-xs leading-relaxed text-white/70">
																{auditSummary(entry.event)}
															</p>
														</li>
													{/each}
												</ol>
											{/if}
										</div>
									</details>

									<!-- App updates -->
									<section
										aria-labelledby="settings-updates-title"
										class="panel rounded-3xl p-3.5 sm:rounded-[28px] sm:p-5 lg:p-6"
									>
										<div class="flex flex-wrap items-start justify-between gap-3">
											<div class="flex min-w-0 items-start gap-2.5 sm:gap-3">
												<span class="{ICON_TILE} text-fuchsia-200">
													<Download class="h-5 w-5" />
												</span>
												<div class="min-w-0">
													<h3
														id="settings-updates-title"
														class="text-[15px] font-extrabold tracking-tight text-white sm:text-base"
													>
														App updates
													</h3>
													<p
														class="mt-0.5 text-[11px] leading-relaxed text-white/50 sm:mt-1 sm:text-xs"
													>
														Check GitHub Releases for a newer Party Player build.
													</p>
												</div>
											</div>
											<button
												type="button"
												class={buttonClass('secondary', 'sm')}
												onclick={() => void checkForUpdates(true)}
												disabled={updateChecking || updateInstalling}
												data-update-check
											>
												{#if updateChecking}
													<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
												{:else}
													<RefreshCw class="h-3.5 w-3.5" />
												{/if}
												{updateChecking ? 'Checking…' : 'Check for updates'}
											</button>
										</div>
										<div
											class="mt-3 rounded-2xl border border-white/[0.06] bg-white/[0.02] p-3 sm:mt-4 sm:p-4"
										>
											{#if updateStatus?.update_available}
												<p class="text-sm font-semibold text-white">
													Party Player {updateStatus.latest_tag ?? updateStatus.latest_version} is available
												</p>
												<p class="mt-0.5 text-xs leading-relaxed text-white/50">
													You're on v{updateStatus.current_version}.
													{#if updateStatus.published_at}
														Published {updateStatus.published_at.slice(0, 10)}.
													{/if}
												</p>
												<div class="mt-2.5 flex flex-wrap items-center gap-1.5">
													{#if updateStatus.install_method !== 'none'}
														<button
															type="button"
															class={buttonClass('primary', 'sm')}
															onclick={() => void installUpdate()}
															disabled={updateInstalling || updateChecking}
															data-update-install
														>
															{#if updateInstalling}
																<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
																{updateProgressLabel ?? 'Installing…'}
															{:else}
																<Download class="h-3.5 w-3.5" />
																Install update
															{/if}
														</button>
													{/if}
													{#if updateStatus.download_url}
														<button
															type="button"
															class={buttonClass(
																updateStatus.install_method !== 'none' ? 'secondary' : 'primary',
																'sm'
															)}
															onclick={() => void openStoredUpdateUrl(updateStatus?.download_url)}
															disabled={updateInstalling}
															data-update-download
														>
															<Download class="h-3.5 w-3.5" />
															{updateStatus.download_label ?? 'Download'}
														</button>
													{/if}
													<button
														type="button"
														class={buttonClass('secondary', 'sm')}
														onclick={() => void openStoredUpdateUrl(updateStatus?.release_url)}
														disabled={updateInstalling}
														data-update-release
													>
														Release page
													</button>
												</div>
												{#if updateInstalling}
													<div class="mt-2.5">
														<p class="text-[11px] text-white/55">
															{updateProgressLabel ?? 'Preparing update…'}
														</p>
														<div
															class="mt-1.5 h-1.5 overflow-hidden rounded-full bg-white/10"
															aria-hidden="true"
														>
															<div
																class="bg-accent-gradient h-full rounded-full transition-[width] duration-200"
																style="width: {updateProgressWidth}%"
															></div>
														</div>
													</div>
												{/if}
											{:else if updateError}
												<p class="text-xs leading-relaxed text-rose-100/80">
													Couldn't check for updates: {updateError}
												</p>
											{:else if updateStatus}
												<p class="text-sm font-semibold text-emerald-100">You're up to date</p>
												<p class="mt-0.5 text-xs leading-relaxed text-white/50">
													Party Player {formatVersionLabel(
														updateStatus.latest_version ?? updateStatus.current_version
													)} is the latest release.
													{#if updateLastCheckedAt}
														Last checked {formatUpdateCheckTime(updateLastCheckedAt)}.
													{/if}
												</p>
											{:else if updateChecking}
												<p class="text-xs text-white/50">Checking GitHub for the latest release…</p>
											{:else}
												<p class="text-xs text-white/50">
													Not checked yet. Automatic checks run on every launch.
												</p>
											{/if}
										</div>
									</section>

									<!-- App info -->
									<section
										aria-label="App information"
										class="flex flex-wrap items-center justify-between gap-2.5 rounded-2xl border border-white/[0.06] bg-white/[0.025] px-3 py-3 sm:gap-3 sm:px-4 sm:py-3.5"
									>
										<div class="flex min-w-0 items-center gap-2.5">
											<img
												src={appLogoUrl}
												alt=""
												class="h-5 w-5 shrink-0 rounded-md ring-1 ring-white/10"
												aria-hidden="true"
											/>
											<span class="truncate text-sm font-medium text-white/75">
												{appInfo?.name || 'Party Player'}
											</span>
										</div>
										<div
											class="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-[11px] text-white/45"
										>
											<a
												href="https://github.com/oOpen/party-player"
												target="_blank"
												rel="noopener noreferrer"
												class="inline-flex items-center gap-1 font-semibold text-fuchsia-200 underline decoration-fuchsia-300/30 underline-offset-2 transition hover:text-fuchsia-100"
											>
												<ExternalLink class="h-3 w-3" />
												GitHub repository
											</a>
											<span aria-hidden="true">·</span>
											<span>AGPL-3.0-or-later</span>
											{#if appInfo}
												<span aria-hidden="true">·</span>
												<span class="font-mono text-white/40">
													{formatVersionLabel(appInfo.version)}{devBranchLabel ? '-dev' : ''} · {appInfo.target}
												</span>
											{:else}
												<span class="skeleton h-4 w-24 rounded-full"></span>
											{/if}
											{#if devBranchLabel}
												<span aria-hidden="true">·</span>
												<span
													class="inline-flex max-w-full items-center gap-1 truncate rounded-full border border-fuchsia-300/25 bg-fuchsia-500/10 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-fuchsia-100"
													title="Development build branch"
												>
													<GitBranch class="h-3 w-3 shrink-0" />
													<span class="truncate">{devBranchLabel}</span>
												</span>
											{/if}
										</div>
									</section>
								</div>
							{/if}
						</div>
						{#if isDesktop}
							<!-- Desktop Now Playing dock: rich controls, full-height artwork, expanded-size waveform -->
							{#if current || pendingProposals.length > 0 || (runtime && !runtime.active)}
								<div
									class="sticky bottom-0 z-20 border-t border-white/[0.07] bg-[#090711] px-5 py-2.5"
								>
									{@render playbackErrorBanner('mb-2')}
									{#if current}
										<section
											aria-label="Now playing"
											class="relative overflow-hidden rounded-2xl border border-white/[0.1] bg-[#0d0a17] shadow-[0_18px_45px_-28px_rgba(0,0,0,0.95)]"
										>
											<NowPlayingBackdrop
												baseUrl={localBaseUrl}
												provider={current.provider}
												sourceId={current.source_id}
												label={current.title}
											/>
											<div class="relative z-10 flex items-center gap-2.5 p-2.5 sm:gap-3 sm:p-3">
												<button
													type="button"
													class="flex shrink-0 self-center rounded-2xl transition hover:brightness-110 focus-visible:ring-2 focus-visible:ring-fuchsia-300 focus-visible:outline-none"
													onclick={openExpandedNowPlaying}
													aria-label="Expand now playing"
													title="Expand now playing"
												>
													<TrackThumb
														baseUrl={localBaseUrl}
														provider={current.provider}
														sourceId={current.source_id}
														label={current.title}
														eager
														class="h-20 w-20 rounded-2xl text-xl ring-1 ring-white/15 sm:h-24 sm:w-24 sm:text-2xl"
													/>
												</button>

												<div class="flex min-w-0 flex-1 flex-col justify-center gap-2">
													<div class="w-full min-w-0">
														<p
															class="truncate text-[15px] leading-tight font-extrabold tracking-tight text-white"
															title={current.title}
														>
															{current.title}
														</p>
														<p
															class="mt-0.5 flex min-w-0 flex-wrap items-center gap-x-1.5 gap-y-0.5 text-[11.5px] leading-snug text-white/65"
														>
															{#if cleanArtist(current.artist)}
																<ArtistLink
																	artist={current.artist}
																	onopen={openArtist}
																	class="max-w-full min-w-0 text-white/85"
																/>
																<span class="text-white/30" aria-hidden="true">·</span>
															{/if}
															<span class="min-w-0 truncate">
																{current.auto_filled ? 'Auto-filled by' : 'Proposed by'}
																<span class="font-semibold text-white/85">
																	{current.display_name ?? 'a guest'}
																</span>
															</span>
															{#if currentIsHost}
																<span
																	class="shrink-0 rounded-full border border-fuchsia-300/25 bg-fuchsia-500/10 px-1.5 py-0.5 text-[9.5px] font-bold tracking-wider text-fuchsia-100 uppercase"
																	aria-label={t('settings.host.badgeAria', {
																		label: hostLabelText
																	})}
																>
																	{hostLabelText}
																</span>
															{/if}
															{#if current.auto_filled}
																<span
																	class="inline-flex shrink-0 items-center gap-1 rounded-full border border-sky-300/20 bg-sky-500/10 px-1.5 py-0.5 text-[9.5px] font-bold tracking-wide text-sky-100 uppercase"
																	title={t('queue.autoFilledTitle')}
																>
																	<WandSparkles class="h-2.5 w-2.5" />
																	{t('queue.autoFilledBadge')}
																</span>
															{/if}
															<span class="text-white/30" aria-hidden="true">·</span>
															<span class="shrink-0">{providerLabel(current.provider)}</span>
															<span class="text-white/30" aria-hidden="true">·</span>
															<span class="shrink-0">Round {current.round}</span>
															{#if current.cached || current.origin}
																<span class="text-white/30" aria-hidden="true">·</span>
																<SearchSourceBadges
																	cached={Boolean(current.cached)}
																	origin={current.origin ?? null}
																	local={current.origin === 'folder'}
																	compact
																/>
															{/if}
															<span class="text-white/30" aria-hidden="true">·</span>
															<span
																class={audioState === 'playing'
																	? 'text-emerald-200'
																	: audioState === 'paused'
																		? 'text-amber-200'
																		: audioState === 'loading'
																			? 'text-fuchsia-200'
																			: 'text-white/50'}
															>
																{#if audioState === 'playing'}Playing{:else if audioState === 'paused'}Paused{:else if audioState === 'loading'}{preparingLabel}{:else}Audio
																	idle{/if}
															</span>
														</p>
														<TrackStatusBadges
															insight={currentInsight}
															showMetrics
															compact
															minimal
															class="mt-1.5"
															onRetryAnalysis={() =>
																void retryAnalysis(current.provider, current.source_id)}
															retrying={isRetryingAnalysis(current.provider, current.source_id)}
														/>
														<div class="mt-1.5 flex flex-wrap items-center gap-1.5">
															{#if transitionChipView}
																{@render transitionChip(true)}
															{/if}
															{@render autoDjToggleChip(true)}
														</div>
													</div>
													<div class="flex flex-wrap items-center gap-2 xl:flex-nowrap">
														<div
															class="flex max-w-full shrink-0 flex-wrap items-center gap-1 sm:gap-1.5"
														>
															<button
																type="button"
																class="bg-accent-gradient flex h-9 w-9 shrink-0 items-center justify-center rounded-full text-white shadow-[0_10px_24px_-12px_rgba(217,70,239,0.8)] transition duration-150 hover:brightness-110 focus-visible:ring-2 focus-visible:ring-fuchsia-300 focus-visible:outline-none active:scale-95 disabled:pointer-events-none disabled:opacity-40 sm:h-10 sm:w-10"
																onclick={() => void togglePlayback()}
																disabled={audioBusy ||
																	(audioState !== 'playing' && audioState !== 'paused')}
																aria-label={audioState === 'paused'
																	? 'Resume playback'
																	: audioState === 'playing'
																		? 'Pause playback'
																		: 'Playback unavailable'}
																title={audioState === 'paused'
																	? 'Resume (Space)'
																	: audioState === 'playing'
																		? 'Pause (Space)'
																		: audioState === 'loading'
																			? 'Starting audio…'
																			: 'Audio idle'}
															>
																{#if audioBusy || audioState === 'loading'}
																	<LoaderCircle class="h-4 w-4 animate-spin" />
																{:else if audioState === 'paused'}
																	<Play class="h-4 w-4 translate-x-[1px] fill-current" />
																{:else}
																	<Pause class="h-4 w-4 fill-current" />
																{/if}
															</button>

															<button
																type="button"
																class="inline-flex h-9 shrink-0 items-center gap-1.5 rounded-full border px-2.5 text-xs font-semibold transition focus-visible:ring-2 focus-visible:ring-fuchsia-300 focus-visible:outline-none disabled:pointer-events-none disabled:opacity-40 {currentLikedByHost
																	? 'border-rose-400/40 bg-rose-500/15 text-rose-100 hover:bg-rose-500/25'
																	: 'border-white/10 bg-white/[0.04] text-white/70 hover:bg-white/[0.09] hover:text-white'}"
																onclick={() => void toggleLikeCurrent()}
																disabled={likeBusy || !current}
																aria-pressed={currentLikedByHost}
																aria-label={currentLikedByHost
																	? 'Unlike this track'
																	: 'Like this track'}
																title={currentLikedByHost ? 'Unlike this track' : 'Like this track'}
															>
																<Heart
																	class="h-3.5 w-3.5 shrink-0 {currentLikedByHost
																		? 'fill-current'
																		: ''} {likeBusy ? 'animate-pulse' : ''}"
																/>
																<span class="font-mono text-[10.5px] tabular-nums">
																	{currentLikeCount}
																</span>
															</button>

															<button
																type="button"
																class={buttonClass('secondary', 'sm', 'px-2 sm:px-3')}
																onclick={() => void skipAction()}
																disabled={skipVoteDisabled}
																title={skipVoteActionTitle}
																aria-label="Skip vote (vote Yes on the current track)"
															>
																{#if skipBusy}
																	<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
																{:else}
																	<SkipForward class="h-3.5 w-3.5" />
																{/if}
																<span class="hidden xl:inline">Skip vote</span>
															</button>

															<button
																type="button"
																class={buttonClass('danger', 'sm', 'px-2 sm:px-3')}
																onclick={requestModerateSkip}
																disabled={moderateBusy}
																title="Host override — remove the current track immediately without a vote (Recorded in audit log)"
																aria-label="Remove current track (host override)"
															>
																{#if moderateBusy}
																	<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
																{:else}
																	<Trash2 class="h-3.5 w-3.5" />
																{/if}
																<span class="hidden xl:inline">Remove</span>
															</button>

															<div class="relative">
																<button
																	type="button"
																	class="flex h-8 w-8 items-center justify-center rounded-full border border-white/10 bg-white/[0.04] text-white/70 transition hover:bg-white/[0.09] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none sm:h-9 sm:w-9"
																	onclick={() => (volumeMenuOpen = !volumeMenuOpen)}
																	aria-label={volume <= 0.005 ? 'Unmute' : 'Volume'}
																	aria-expanded={volumeMenuOpen}
																	title="Volume (M to mute)"
																>
																	{#if volume <= 0.005}
																		<VolumeX class="h-4 w-4" />
																	{:else}
																		<Volume2 class="h-4 w-4" />
																	{/if}
																</button>
																{#if volumeMenuOpen}
																	<div
																		class="absolute right-0 bottom-full z-50 mb-2 w-56 rounded-2xl border border-white/10 bg-[#15111f] p-3 shadow-[0_24px_60px_-20px_rgba(0,0,0,0.95)]"
																	>
																		{@render volumeControl('Playback volume', true)}
																	</div>
																{/if}
															</div>

															<button
																type="button"
																class="flex h-8 w-8 items-center justify-center rounded-full border border-white/10 bg-white/[0.04] text-white/70 transition hover:bg-white/[0.09] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none sm:h-9 sm:w-9"
																onclick={openExpandedLyrics}
																aria-label="Show lyrics"
																title="Lyrics (L)"
															>
																<Captions class="h-4 w-4" />
															</button>

															<button
																type="button"
																class="flex h-8 w-8 items-center justify-center rounded-full border border-white/10 bg-white/[0.04] text-white/70 transition hover:bg-white/[0.09] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none sm:h-9 sm:w-9"
																onclick={openExpandedNowPlaying}
																aria-label="Expand now playing"
																title="Expand now playing"
															>
																<Maximize2 class="h-4 w-4" />
															</button>
														</div>
														<div class="flex min-w-[10rem] flex-1 items-center gap-2 sm:gap-2.5">
															<div class="min-w-0 flex-1">
																{@render nowWaveform('md')}
															</div>
															<span
																class="shrink-0 font-mono text-[9.5px] whitespace-nowrap text-white/65 tabular-nums sm:text-[10.5px]"
															>
																{formatDuration(displayPosition ?? 0)} / {formatDuration(
																	durationSecs
																)}
															</span>
															{#if waveformLoading}
																<span
																	class="hidden shrink-0 text-[10px] font-medium text-white/40 xl:inline"
																>
																	Preparing waveform…
																</span>
															{:else if waveformUnavailable}
																<span
																	class="hidden shrink-0 text-[10px] font-medium text-white/40 xl:inline"
																	title={waveform?.error ??
																		'Waveform unavailable — using a linear progress bar'}
																>
																	Linear bar
																</span>
															{/if}
														</div>
													</div>
													{@render skipVoteStatus(true)}

													{#if audioState === 'loading'}
														<div class="flex items-center gap-2">
															<LoaderCircle
																class="h-3 w-3 shrink-0 animate-spin text-fuchsia-200"
															/>
															<span
																class="min-w-0 truncate text-[10.5px] font-semibold text-white/65"
															>
																{preparingLabel}
															</span>
															<div
																class="relative h-1 min-w-[60px] flex-1 overflow-hidden rounded-full bg-white/[0.1]"
															>
																{#if playback?.preparing && playback.prepare_progress != null}
																	<div
																		class="bg-accent-gradient h-full rounded-full transition-[width] duration-300"
																		style="width: {Math.min(
																			100,
																			Math.max(0, playback.prepare_progress * 100)
																		)}%"
																	></div>
																{:else}
																	<div class="progress-indeterminate"></div>
																{/if}
															</div>
														</div>
													{/if}
												</div>
											</div>
										</section>
									{:else if (runtime && !runtime.active) || pendingProposals.length > 0}
										<section
											aria-label="Now playing"
											class="flex min-h-[72px] items-center gap-2.5 rounded-2xl border border-white/[0.07] bg-white/[0.03] px-3 py-2.5 sm:min-h-[84px] sm:gap-3 sm:px-3.5 sm:py-3"
										>
											{#if runtime && !runtime.active}
												<span
													class="flex h-11 w-11 shrink-0 items-center justify-center rounded-2xl border border-white/10 bg-white/[0.04] text-white/65"
												>
													<Power class="h-5 w-5" />
												</span>
												<div class="min-w-0 flex-1">
													<p class="text-sm font-bold text-white/90">
														The party is taking a quick break
													</p>
													<p class="mt-0.5 truncate text-[11.5px] text-white/55">
														Start the party to open guest access and bring the music back.
													</p>
												</div>
												<button
													type="button"
													class={buttonClass('primary', 'sm')}
													onclick={() => void startPartyAction()}
													disabled={runtimeBusy !== null}
												>
													{#if runtimeBusy === 'start'}
														<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
													{:else}
														<Power class="h-3.5 w-3.5" />
													{/if}
													Start party
												</button>
											{:else if pendingProposals.length > 0}
												<span
													class="flex h-11 w-11 shrink-0 items-center justify-center rounded-full border border-white/10 bg-white/[0.04] text-fuchsia-200"
												>
													<LoaderCircle class="h-5 w-5 animate-spin" />
												</span>
												<div class="min-w-0 flex-1">
													<p class="text-sm font-bold text-white/90">Cueing up the next track…</p>
													<p class="mt-0.5 truncate text-[11.5px] text-white/55">
														<span class="font-semibold text-white/75">
															{pendingProposals[0].title}
														</span>
														by {pendingProposals[0].display_name} starts automatically.
													</p>
												</div>
											{/if}
										</section>
									{/if}
								</div>
							{/if}
						{:else if current}
							<!-- Compact mobile Now Playing dock; advanced controls live in the expanded sheet -->
							<div
								class="sticky bottom-0 z-20 border-t border-white/[0.07] bg-[#090711]/95 px-3 pt-2 pb-2"
							>
								{@render playbackErrorBanner('mb-2')}
								<section aria-label="Now playing" class="relative flex flex-col gap-2">
									<div class="grid grid-cols-[44px_minmax(0,1fr)_auto] items-center gap-2.5">
										<button
											type="button"
											class="flex h-11 w-11 shrink-0 items-center justify-center rounded-xl transition hover:brightness-110 focus-visible:ring-2 focus-visible:ring-fuchsia-300 focus-visible:outline-none"
											onclick={openExpandedNowPlaying}
											aria-label="Expand now playing"
											title="Expand now playing"
										>
											<TrackThumb
												baseUrl={localBaseUrl}
												provider={current.provider}
												sourceId={current.source_id}
												label={current.title}
												eager
												class="h-11 w-11 rounded-xl text-xs ring-1 ring-white/15"
											/>
										</button>
										<div class="min-w-0">
											<p
												class="line-clamp-2 text-[13px] leading-tight font-bold tracking-tight [overflow-wrap:anywhere] text-white"
												title={current.title}
											>
												{current.title}
											</p>
											<p
												class="mt-0.5 flex min-w-0 flex-wrap items-center gap-x-1.5 gap-y-0.5 text-[11px] leading-tight text-white/65"
											>
												{#if cleanArtist(current.artist)}
													<ArtistLink
														artist={current.artist}
														onopen={openArtist}
														class="max-w-full text-white/80"
													/>
													<span aria-hidden="true" class="text-white/30">·</span>
												{/if}
												{#if audioState === 'loading'}
													{preparingLabel}
												{:else}
													<span class="truncate">
														{current.display_name ?? 'a guest'}<span
															class="hidden min-[380px]:inline"
														>
															· {providerLabel(current.provider)}
														</span>
													</span>
												{/if}
												{#if current.auto_filled}
													<span
														class="inline-flex shrink-0 items-center gap-1 rounded-full border border-sky-300/20 bg-sky-500/10 px-1.5 py-0.5 text-[9px] font-bold tracking-wide text-sky-100 uppercase"
														title={t('queue.autoFilledTitle')}
													>
														<WandSparkles class="h-2.5 w-2.5" />
														{t('queue.autoFilledBadge')}
													</span>
												{/if}
												{#if current.cached || current.origin}
													<SearchSourceBadges
														cached={Boolean(current.cached)}
														origin={current.origin ?? null}
														local={current.origin === 'folder'}
														compact
													/>
												{/if}
											</p>
										</div>
										<div class="flex shrink-0 items-center gap-1">
											<button
												type="button"
												class="bg-accent-gradient flex h-11 w-11 shrink-0 items-center justify-center rounded-full text-white shadow-[0_10px_24px_-12px_rgba(217,70,239,0.8)] transition duration-150 hover:brightness-110 focus-visible:ring-2 focus-visible:ring-fuchsia-300 focus-visible:outline-none active:scale-95 disabled:pointer-events-none disabled:opacity-40"
												onclick={() => void togglePlayback()}
												disabled={audioBusy ||
													(audioState !== 'playing' && audioState !== 'paused')}
												aria-label={audioState === 'paused'
													? 'Resume playback'
													: audioState === 'playing'
														? 'Pause playback'
														: 'Playback unavailable'}
												title={audioState === 'paused'
													? 'Resume (Space)'
													: audioState === 'playing'
														? 'Pause (Space)'
														: audioState === 'loading'
															? 'Starting audio…'
															: 'Audio idle'}
											>
												{#if audioBusy || audioState === 'loading'}
													<LoaderCircle class="h-4 w-4 animate-spin" />
												{:else if audioState === 'paused'}
													<Play class="h-4 w-4 translate-x-[1px] fill-current" />
												{:else}
													<Pause class="h-4 w-4 fill-current" />
												{/if}
											</button>
											<button
												type="button"
												class="flex h-11 w-11 shrink-0 items-center justify-center rounded-full border border-white/10 bg-white/[0.04] text-white/75 transition hover:bg-white/[0.09] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-40"
												onclick={() => void skipAction()}
												disabled={skipVoteDisabled}
												title={skipVoteActionTitle}
												aria-label="Skip vote (vote Yes on the current track)"
											>
												{#if skipBusy}
													<LoaderCircle class="h-4 w-4 animate-spin" />
												{:else}
													<SkipForward class="h-4 w-4" />
												{/if}
											</button>
											<button
												type="button"
												class="flex h-11 w-11 shrink-0 items-center justify-center rounded-full border border-white/10 bg-white/[0.04] text-white/75 transition hover:bg-white/[0.09] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
												onclick={openExpandedNowPlaying}
												aria-label="Expand now playing"
												title="Expand now playing"
											>
												<Maximize2 class="h-4 w-4" />
											</button>
										</div>
									</div>
									<div class="flex items-center gap-2">
										<div class="min-w-0 flex-1">
											{@render nowWaveform('md')}
										</div>
										<span
											class="shrink-0 font-mono text-[10px] whitespace-nowrap text-white/60 tabular-nums"
										>
											{formatDuration(displayPosition ?? 0)} / {formatDuration(durationSecs)}
										</span>
										<button
											type="button"
											class="inline-flex h-8 shrink-0 items-center gap-1 rounded-full border px-2.5 text-[10px] font-semibold transition focus-visible:ring-2 focus-visible:ring-fuchsia-300 focus-visible:outline-none disabled:pointer-events-none disabled:opacity-40 {currentLikedByHost
												? 'border-rose-400/40 bg-rose-500/15 text-rose-100 hover:bg-rose-500/25'
												: 'border-white/10 bg-white/[0.04] text-white/70 hover:bg-white/[0.09] hover:text-white'}"
											onclick={() => void toggleLikeCurrent()}
											disabled={likeBusy || !current}
											aria-pressed={currentLikedByHost}
											aria-label={currentLikedByHost ? 'Unlike this track' : 'Like this track'}
											title={currentLikedByHost ? 'Unlike this track' : 'Like this track'}
										>
											<Heart
												class="h-3.5 w-3.5 shrink-0 {currentLikedByHost
													? 'fill-current'
													: ''} {likeBusy ? 'animate-pulse' : ''}"
											/>
											<span class="font-mono tabular-nums">{currentLikeCount}</span>
										</button>
									</div>
								</section>
							</div>
						{/if}
					</div>
				{/if}
			</main>

			<!-- Mobile backdrop for the Up next slide-over -->
			{#if mobileQueueOpen}
				<button
					type="button"
					class="fixed inset-0 z-40 bg-black/70 lg:hidden"
					onclick={() => (mobileQueueOpen = false)}
					aria-label="Close up next"
				></button>
			{/if}

			<!-- Right column: Up next queue on desktop, slide-over on mobile -->
			<aside
				id="queue-panel"
				aria-label="Up next queue"
				inert={expandedOpen || collectionFoldersOpen || (!isDesktop && !mobileQueueOpen)}
				aria-hidden={expandedOpen || collectionFoldersOpen || (!isDesktop && !mobileQueueOpen)
					? 'true'
					: undefined}
				class="fixed inset-y-0 right-0 z-50 flex w-[92vw] max-w-[360px] flex-col overflow-hidden border-l border-white/[0.07] bg-[#0a0812] pt-[env(safe-area-inset-top)] pb-[env(safe-area-inset-bottom)] shadow-[-24px_0_60px_-30px_rgba(0,0,0,0.9)] transition-[transform,opacity] duration-200 ease-out lg:pointer-events-auto lg:static lg:z-auto lg:w-[330px] lg:shrink-0 lg:translate-x-0 lg:bg-[#0a0812]/60 lg:pt-0 lg:pb-0 lg:opacity-100 lg:shadow-none {mobileQueueOpen
					? 'translate-x-0 opacity-100'
					: 'pointer-events-none translate-x-full opacity-0'}"
			>
				<header class="shrink-0 space-y-2 border-b border-white/[0.07] px-4 py-3.5">
					<div class="flex items-center justify-between gap-2">
						<div class="flex min-w-0 items-center gap-2.5">
							<span class="{ICON_TILE} h-9 w-9 rounded-xl text-sky-200">
								<ListMusic class="h-4 w-4" />
							</span>
							<div class="min-w-0">
								<h3
									class="flex items-center gap-2 text-sm font-extrabold tracking-tight text-white"
								>
									Up next
									<span
										class="inline-flex h-5 min-w-5 items-center justify-center rounded-full border border-white/[0.08] bg-white/[0.05] px-1.5 font-mono text-[10px] font-semibold text-white/60 tabular-nums"
									>
										{pendingProposals.length}
									</span>
								</h3>
								<p class="truncate text-[11px] leading-snug text-white/45">
									Fair queue · one title per person
								</p>
							</div>
						</div>
						<button
							bind:this={mobileQueueCloseEl}
							type="button"
							class="flex h-9 w-9 items-center justify-center rounded-full border border-white/10 bg-white/[0.05] text-white/70 transition hover:bg-white/[0.1] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none lg:hidden"
							onclick={() => (mobileQueueOpen = false)}
							aria-label="Close up next"
							title="Close"
						>
							<X class="h-4 w-4" />
						</button>
					</div>
					<div class="flex flex-wrap items-center gap-2">
						{#if queueDurationLabel}
							<span
								class="inline-flex h-6 items-center rounded-full border border-white/[0.08] bg-white/[0.04] px-2 text-[10.5px] font-semibold text-white/55 tabular-nums"
								title="Estimated total duration of queued tracks"
							>
								{queueDurationLabel}
							</span>
						{/if}
						{#if autoFillPending}
							<span
								class="inline-flex h-6 items-center gap-1 rounded-full border border-sky-300/20 bg-sky-500/10 px-2 text-[10.5px] font-semibold text-sky-100"
								title={t('queue.autoFilledTitle')}
							>
								<WandSparkles class="h-3 w-3" />
								{t('queue.autoFillPendingChip')}
							</span>
						{/if}
						<button
							type="button"
							role="switch"
							aria-checked={appSettings ? autoFillEnabled : false}
							aria-busy={!appSettings || autoFillBusy}
							aria-label={t('queue.autoFillToggleAria')}
							class="ml-auto inline-flex h-11 shrink-0 items-center gap-1.5 rounded-full border border-white/[0.07] bg-white/[0.03] px-3 text-left transition hover:border-white/15 hover:bg-white/[0.06] focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-50 sm:h-8 sm:px-2.5"
							disabled={autoFillBusy || !appSettings}
							onclick={() => void toggleAutoFillEnabledAction()}
							title={!appSettings
								? t('queue.autoFillToggleLabel')
								: autoFillEnabled
									? t('queue.autoFillDisableTitle')
									: t('queue.autoFillEnableTitle')}
						>
							<span class="text-[10.5px] font-semibold text-white/65">
								{t('queue.autoFillToggleLabel')}
							</span>
							<span
								class="text-[9.5px] font-bold tracking-wide uppercase {appSettings &&
								autoFillEnabled
									? 'text-sky-200'
									: 'text-white/40'}"
							>
								{!appSettings
									? '…'
									: autoFillEnabled
										? t('queue.autoFillStateOn')
										: t('queue.autoFillStateOff')}
							</span>
							<span
								class="relative inline-flex h-5 w-9 shrink-0 rounded-full border transition {appSettings &&
								autoFillEnabled
									? 'border-emerald-300/30 bg-emerald-400/30'
									: 'border-white/10 bg-white/[0.06]'}"
								aria-hidden="true"
							>
								<span
									class="absolute top-1/2 h-3.5 w-3.5 -translate-y-1/2 rounded-full bg-white shadow transition-all {appSettings &&
									autoFillEnabled
										? 'left-[18px]'
										: 'left-0.5'} {autoFillBusy ? 'animate-pulse' : ''}"
								></span>
							</span>
						</button>
					</div>
					<p
						class="cursor-help text-[11.5px] leading-relaxed text-white/55"
						title={fairnessTooltip}
					>
						{fairQueueHint}
					</p>
				</header>

				<div
					id="right-panel-queue"
					role="region"
					aria-label="Up next queue"
					class="flex min-h-0 flex-1 flex-col"
				>
					{#if !booted}
						<div class="space-y-2 p-3" aria-busy="true" aria-label="Loading queue">
							{#each [0, 1, 2] as index (index)}
								<div
									class="flex items-center gap-3 rounded-2xl border border-white/[0.04] bg-white/[0.025] p-2.5"
								>
									<div class="skeleton h-12 w-12 shrink-0 rounded-xl"></div>
									<div class="min-w-0 flex-1 space-y-2">
										<div class="skeleton h-3.5 w-4/5 rounded-full"></div>
										<div class="skeleton h-3 w-1/2 rounded-full"></div>
									</div>
								</div>
							{/each}
						</div>
					{:else if pendingProposals.length === 0}
						<div
							class="flex min-h-0 flex-1 flex-col items-center justify-center px-6 py-8 text-center"
						>
							<span
								class="flex h-11 w-11 items-center justify-center rounded-2xl border border-white/[0.07] bg-white/[0.04] text-white/35"
							>
								<ListMusic class="h-5 w-5" />
							</span>
							<p class="mt-3 text-sm font-semibold text-white/80">{t('queue.emptyTitle')}</p>
							<p class="mt-1 max-w-[240px] text-xs leading-relaxed text-white/45">
								{t('queue.emptyDetail')}
							</p>
							<p
								class="mt-2 max-w-[260px] text-[11px] leading-relaxed {autoFillEnabled
									? 'text-sky-200/75'
									: 'text-white/40'}"
								role="status"
								aria-live="polite"
							>
								{autoFillEnabled ? t('queue.emptyAutoFillOn') : t('queue.emptyAutoFillOff')}
							</p>
							<div class="mt-4 flex flex-wrap items-center justify-center gap-2">
								<button
									type="button"
									class={buttonClass('primary', 'sm')}
									disabled={autoFillRequestBusy || Boolean(current) || !autoFillEnabled}
									title={current
										? t('queue.addAutomaticallyUnavailable')
										: !autoFillEnabled
											? t('queue.autoFillDisabledTitle')
											: t('queue.addAutomatically')}
									onclick={() => void requestAutoFillAction()}
								>
									{#if autoFillRequestBusy}
										<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
										{t('queue.addAutomaticallyBusy')}
									{:else}
										<WandSparkles class="h-3.5 w-3.5" />
										{t('queue.addAutomatically')}
									{/if}
								</button>
								<button type="button" class={buttonClass('secondary', 'sm')} onclick={focusSearch}>
									<Search class="h-3.5 w-3.5" />
									Search a track
								</button>
							</div>
						</div>
					{:else}
						<ol class="min-h-0 flex-1 space-y-2 overflow-y-auto p-3">
							{#each queueGroups as group, groupIndex (group.round)}
								<li
									class="flex items-center gap-2 px-1 {groupIndex === 0 ? 'pt-0' : 'pt-2'} pb-1"
									role="separator"
									aria-label="Round {group.round}"
								>
									<span class="h-px flex-1 bg-white/[0.08]"></span>
									<span
										class="inline-flex items-center gap-1.5 rounded-full border px-2 py-0.5 text-[10px] font-bold tracking-[0.14em] uppercase {group.round ===
										(snapshot?.current_round?.number ?? queueGroups[0]?.round)
											? 'border-fuchsia-300/20 bg-fuchsia-500/10 text-fuchsia-100'
											: 'border-white/[0.07] bg-white/[0.03] text-white/45'}"
									>
										Round {group.round}
										{#if group.round === (snapshot?.current_round?.number ?? queueGroups[0]?.round)}
											· current
										{/if}
										<span class="font-mono text-[9px] opacity-60">
											{group.items.length}
										</span>
									</span>
									<span class="h-px flex-1 bg-white/[0.08]"></span>
								</li>
								{#each group.items as proposal, itemIndex (proposal.proposal_id)}
									<li
										class="rise-in flex items-center gap-3 rounded-2xl border px-3 py-2.5 transition duration-150 {groupIndex ===
											0 && itemIndex === 0
											? 'border-fuchsia-300/20 bg-fuchsia-500/[0.06]'
											: 'border-transparent bg-white/[0.03] hover:border-white/[0.07] hover:bg-white/[0.05]'}"
									>
										<TrackThumb
											baseUrl={localBaseUrl}
											provider={proposal.provider ?? null}
											sourceId={proposal.source_id ?? null}
											label={proposal.title}
											class="h-14 w-14 shrink-0 self-center rounded-2xl text-base ring-1 ring-white/10"
										/>
										<div class="min-w-0 flex-1">
											<p
												class="line-clamp-2 text-[13px] leading-snug font-semibold [overflow-wrap:anywhere] text-white/95"
												title={proposal.title}
											>
												{proposal.title}
											</p>
											{#if cleanArtist(proposal.artist) || proposal.cached || proposal.origin}
												<div
													class="mt-0.5 flex min-w-0 flex-wrap items-center gap-x-1.5 gap-y-0.5 text-[11px] text-white/55"
												>
													{#if cleanArtist(proposal.artist)}
														<ArtistLink
															artist={proposal.artist}
															onopen={openArtist}
															class="max-w-full text-white/70"
														/>
													{/if}
													<SearchSourceBadges
														cached={Boolean(proposal.cached)}
														origin={proposal.origin ?? null}
														local={proposal.origin === 'folder'}
														compact
													/>
												</div>
											{/if}
											<p
												class="mt-1 flex min-w-0 flex-wrap items-center gap-1.5 text-[11.5px] text-white/60"
											>
												<span class="shrink-0 font-mono text-[10px] text-white/45 tabular-nums">
													{String(itemIndex + 1).padStart(2, '0')}
												</span>
												<span class="truncate">{proposal.display_name}</span>
												{#if proposal.auto_filled}
													<span
														class="inline-flex shrink-0 items-center gap-1 rounded-full border border-sky-300/20 bg-sky-500/10 px-1.5 py-0.5 text-[9px] font-bold tracking-wide text-sky-100 uppercase"
														title={t('queue.autoFilledTitle')}
													>
														<WandSparkles class="h-2.5 w-2.5" />
														{t('queue.autoFilledBadge')}
													</span>
												{/if}
												{#if proposal.participant === 'host' || proposal.participant === hostParticipantId}
													<span
														class="shrink-0 rounded-full border border-fuchsia-300/25 bg-fuchsia-500/10 px-1.5 py-0.5 text-[9px] font-bold tracking-wider text-fuchsia-100 uppercase"
														aria-label={t('settings.host.badgeAria', { label: hostLabelText })}
													>
														{hostLabelText}
													</span>
												{/if}
												{#if groupIndex === 0 && itemIndex === 0}
													<span
														class="ml-auto inline-flex shrink-0 items-center gap-1 text-[10px] font-bold tracking-[0.12em] text-fuchsia-200 uppercase"
													>
														<span class="h-1 w-1 rounded-full bg-fuchsia-300"></span>
														up next
													</span>
												{/if}
											</p>
											<AnalysisProgress
												insight={insightFor(proposal.provider, proposal.source_id)}
												class="mt-2"
												onRetryAnalysis={() =>
													void retryAnalysis(proposal.provider, proposal.source_id)}
												retrying={isRetryingAnalysis(proposal.provider, proposal.source_id)}
											/>
											<TrackStatusBadges
												insight={insightFor(proposal.provider, proposal.source_id)}
												showMetrics
												showStatus={false}
												compact
												minimal
												class="mt-1.5"
											/>
											{#if groupIndex === 0 && itemIndex === 0 && currentTransitionSummary}
												<button
													type="button"
													class="mt-1.5 flex max-w-full min-w-0 items-center gap-1 rounded-full border border-white/[0.08] bg-white/[0.04] px-2 py-0.5 text-[10px] font-semibold text-white/65 transition hover:border-fuchsia-300/25 hover:bg-fuchsia-500/10 hover:text-fuchsia-100 focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
													onpointerenter={loadTransitionSheet}
													onfocus={loadTransitionSheet}
													onclick={openTransitionSheet}
													aria-label="Change transition mix for the next track"
													title="Change transition mix"
												>
													<Sparkles class="h-3 w-3 shrink-0 text-fuchsia-200" />
													<span class="truncate">{currentTransitionSummary}</span>
												</button>
											{/if}
										</div>
										<button
											type="button"
											class="relative flex h-9 w-9 shrink-0 items-center justify-center rounded-full border border-white/10 bg-black/20 text-white/55 transition after:absolute after:-inset-1 after:content-[''] hover:border-rose-400/30 hover:bg-rose-500/15 hover:text-rose-100 focus-visible:ring-2 focus-visible:ring-rose-400/70 focus-visible:outline-none disabled:opacity-40 sm:h-8 sm:w-8"
											onclick={() => void removePendingProposalAction(proposal)}
											disabled={removingProposalId !== null}
											aria-label={proposal.auto_filled
												? t('queue.autoFilledRemoveAria', { title: proposal.title })
												: `Remove ${proposal.title} from the queue`}
											title={proposal.auto_filled
												? t('queue.autoFilledTitle')
												: 'Remove from queue (host moderation)'}
										>
											{#if removingProposalId === proposal.proposal_id}
												<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
											{:else}
												<Trash2 class="h-3.5 w-3.5" />
											{/if}
										</button>
									</li>
								{/each}
							{/each}
						</ol>
					{/if}
				</div>
			</aside>
		</div>

		<!-- Mobile bottom navigation: compact, safe-area aware -->
		<nav
			inert={expandedOpen || mobileQueueOpen || collectionFoldersOpen}
			class="shrink-0 border-t border-white/[0.07] bg-[#0a0812] px-1.5 pt-1 lg:hidden"
			style="padding-bottom: max(0.25rem, env(safe-area-inset-bottom));"
			aria-label="Workspaces"
		>
			<ul class="grid grid-cols-7 gap-0.5 sm:gap-1">
				{#each MOBILE_NAV_ITEMS as item (item.id)}
					{const Icon = $derived(item.icon)}
					<li>
						<button
							type="button"
							class="flex h-[46px] w-full flex-col items-center justify-center gap-0.5 rounded-xl px-1 text-[10px] leading-none font-semibold transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none {workspace ===
							item.id
								? 'bg-white/[0.08] text-white ring-1 ring-white/10'
								: 'text-white/55 hover:bg-white/[0.05] hover:text-white'}"
							aria-current={workspace === item.id ? 'page' : undefined}
							onpointerenter={() => prefetchWorkspace(item.id)}
							onfocus={() => prefetchWorkspace(item.id)}
							onclick={() => selectWorkspace(item.id)}
						>
							<span
								class="relative flex h-5 w-5 items-center justify-center rounded-md {workspace ===
								item.id
									? 'bg-accent-gradient text-white shadow-[0_8px_20px_-10px_rgba(217,70,239,0.8)]'
									: 'bg-white/[0.05] text-white/55'}"
							>
								<Icon class="h-3 w-3" />
								{#if item.id === 'salon' && pendingJoins.length > 0}
									<span
										class="absolute -top-1.5 -right-2 inline-flex h-4 min-w-4 items-center justify-center rounded-full bg-amber-400/25 px-1 text-[9px] font-bold text-amber-100 tabular-nums"
									>
										{pendingJoins.length > 9 ? '9+' : pendingJoins.length}
									</span>
								{/if}
							</span>
							<span class="truncate">{item.label}</span>
						</button>
					</li>
				{/each}
			</ul>
		</nav>
	</div>
</div>

<!-- Music folders management dialog -->
{#if collectionFoldersOpen}
	<div
		class="fixed inset-0 z-[65] flex items-center justify-center p-3 sm:p-4"
		inert={confirmRemoveFolder !== null}
	>
		<button
			type="button"
			class="absolute inset-0 cursor-default bg-black/75"
			onclick={closeCollectionFoldersDialog}
			aria-label="Close music folders"
		></button>
		<div
			bind:this={collectionFoldersDialogEl}
			role="dialog"
			aria-modal="true"
			aria-labelledby="collection-folders-dialog-title"
			class="relative flex max-h-[min(88dvh,760px)] w-full max-w-2xl flex-col overflow-hidden rounded-[28px] border border-white/10 bg-[#14101f] shadow-[0_40px_90px_-30px_rgba(0,0,0,0.95)]"
		>
			<div
				class="flex shrink-0 items-start justify-between gap-3 border-b border-white/[0.07] px-4 py-3.5 sm:px-5"
			>
				<div class="flex min-w-0 items-center gap-2.5">
					<span class="{ICON_TILE} h-9 w-9 rounded-xl text-violet-200">
						<FolderOpen class="h-4 w-4" />
					</span>
					<div class="min-w-0">
						<h3
							id="collection-folders-dialog-title"
							class="flex flex-wrap items-center gap-2 text-sm font-extrabold tracking-tight text-white sm:text-base"
						>
							Music folders
							<span
								class="inline-flex h-5 min-w-5 items-center justify-center rounded-full border border-white/[0.07] bg-white/[0.04] px-1.5 font-mono text-[10px] font-semibold text-white/55 tabular-nums"
							>
								{collectionFolders.length}
							</span>
						</h3>
						<p class="mt-0.5 text-[11px] leading-snug text-white/45">
							Add, rescan or remove local music folders. Files stay on disk.
						</p>
					</div>
				</div>
				<button
					bind:this={collectionFoldersCloseEl}
					type="button"
					class="flex h-9 w-9 shrink-0 items-center justify-center rounded-full border border-white/10 bg-white/[0.05] text-white/70 transition hover:bg-white/[0.1] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
					onclick={closeCollectionFoldersDialog}
					aria-label="Close music folders"
					title="Close"
				>
					<X class="h-4 w-4" />
				</button>
			</div>

			<div class="min-h-0 flex-1 space-y-3 overflow-y-auto p-3 sm:p-4">
				<div class="flex flex-wrap items-center gap-2">
					<button
						type="button"
						class={buttonClass('primary', 'md', 'h-10')}
						onclick={() => void pickCollectionFoldersAction()}
						disabled={collectionPickBusy}
						title="Choose one or more music folders"
					>
						{#if collectionPickBusy}
							<LoaderCircle class="h-4 w-4 animate-spin" />
						{:else}
							<FolderPlus class="h-4 w-4" />
						{/if}
						{collectionPickBusy ? 'Adding folders…' : 'Add folders'}
					</button>
					<button
						type="button"
						class={buttonClass('secondary', 'md', 'h-10')}
						onclick={() => (collectionPathOpen = !collectionPathOpen)}
						aria-expanded={collectionPathOpen}
						title="Enter a folder path manually"
					>
						<FolderOpen class="h-4 w-4" />
						Path
					</button>
				</div>

				{@render collectionPickErrorBanner('')}

				{#if collectionPathOpen}
					<form
						class="rounded-2xl border border-white/[0.07] bg-black/15 p-3"
						onsubmit={(event) => {
							event.preventDefault();
							void addCollectionPathAction();
						}}
					>
						<label
							for="collection-path-input"
							class="text-[11px] font-semibold tracking-[0.16em] text-white/45 uppercase"
						>
							Folder path
						</label>
						<div class="mt-2 flex flex-col gap-2 sm:flex-row">
							<input
								id="collection-path-input"
								bind:value={collectionManualPath}
								type="text"
								autocomplete="off"
								autocapitalize="none"
								spellcheck="false"
								placeholder="Path to a music folder on this device"
								class="h-11 min-w-0 flex-1 rounded-2xl border border-white/10 bg-black/25 px-3.5 text-sm text-white placeholder:text-white/30 focus:border-fuchsia-400/60 focus:ring-2 focus:ring-fuchsia-400/20 focus:outline-none"
							/>
							<button
								type="submit"
								class={buttonClass('primary', 'md', 'h-11')}
								disabled={collectionAddPathBusy || !collectionManualPath.trim()}
							>
								{#if collectionAddPathBusy}
									<LoaderCircle class="h-4 w-4 animate-spin" />
								{:else}
									<FolderPlus class="h-4 w-4" />
								{/if}
								Add folder
							</button>
						</div>
						<p class="mt-2 text-[11px] leading-relaxed text-white/40">
							Files stay where they are. Party Player only reads them and stores analysis in its own
							app data.
						</p>
					</form>
				{/if}

				{#if collectionFolders.length === 0}
					<div class="rounded-2xl border border-dashed border-white/10 px-4 py-8 text-center">
						<span
							class="mx-auto flex h-11 w-11 items-center justify-center rounded-2xl border border-white/[0.07] bg-white/[0.04] text-white/35"
						>
							<FolderOpen class="h-5 w-5" />
						</span>
						<p class="mt-3 text-sm font-semibold text-white/80">No music folders yet</p>
						<p class="mx-auto mt-1 max-w-sm text-xs leading-relaxed text-white/45">
							{t('collection.folder.emptyHint')}
						</p>
					</div>
				{:else}
					<ul class="space-y-2">
						{#each collectionFolders as folder (folder.id)}
							{const folderBusy = $derived(collectionFolderBusyId === folder.id)}
							{const folderScanState = $derived(collectionFolderScanState(folder))}
							{const folderScanPercent = $derived(collectionFolderScanPercent(folder))}
							{const folderScanActive = $derived(folderScanState !== 'idle')}
							{const folderStorage = $derived(collectionFolderStorageLabel(folder))}
							{const folderDiscoveredCount = $derived(
								typeof folder.scan_discovered_count === 'number' &&
									Number.isFinite(folder.scan_discovered_count)
									? Math.max(0, Math.floor(folder.scan_discovered_count))
									: null
							)}
							<li
								class="rounded-2xl border border-white/[0.06] bg-white/[0.025] p-3"
								aria-busy={folderBusy || folderScanState === 'scanning'}
							>
								<div class="flex flex-wrap items-start gap-3">
									<span
										class="flex h-10 w-10 shrink-0 items-center justify-center rounded-2xl border border-white/[0.07] bg-white/[0.05] {folder.available
											? 'text-violet-200'
											: 'text-rose-200'}"
									>
										{#if folder.available}
											<FolderOpen class="h-5 w-5" />
										{:else}
											<TriangleExclamationPoint class="h-5 w-5" />
										{/if}
									</span>
									<div class="min-w-0 flex-1">
										<div class="flex flex-wrap items-center gap-2">
											<p class="truncate text-sm font-bold text-white" title={folder.name}>
												{folder.name}
											</p>
											{#if folderStorage}
												<span
													class="inline-flex shrink-0 items-center rounded-full border border-sky-300/20 bg-sky-500/10 px-2 py-0.5 text-[9.5px] font-bold tracking-wide text-sky-100 uppercase"
												>
													{folderStorage === 'internal'
														? t('collection.folder.storageInternal')
														: t('collection.folder.storageSd')}
												</span>
											{/if}
											{#if !folder.available}
												<span
													class="inline-flex shrink-0 items-center rounded-full border border-rose-400/25 bg-rose-500/10 px-2 py-0.5 text-[9.5px] font-bold tracking-wide text-rose-100 uppercase"
												>
													Unavailable
												</span>
											{/if}
											{#if folderScanState === 'queued'}
												<span
													class="inline-flex shrink-0 items-center gap-1 rounded-full border border-amber-300/25 bg-amber-400/10 px-2 py-0.5 text-[9.5px] font-bold tracking-wide text-amber-100"
												>
													<Clock3 class="h-2.5 w-2.5" aria-hidden="true" />
													{t('collection.folder.queued')}
												</span>
											{:else if folderScanState === 'scanning'}
												<span
													class="inline-flex shrink-0 items-center gap-1 rounded-full border border-fuchsia-300/25 bg-fuchsia-500/10 px-2 py-0.5 text-[9.5px] font-bold tracking-wide text-fuchsia-100"
												>
													<LoaderCircle class="h-2.5 w-2.5 animate-spin" aria-hidden="true" />
													{folderScanPercent != null
														? t('collection.folder.scanningPercent', {
																percent: folderScanPercent
															})
														: t('collection.folder.scanning')}
												</span>
											{/if}
										</div>
										<p
											class="mt-0.5 truncate font-mono text-[10.5px] text-white/40"
											title={folder.location_kind === 'tree' ? folder.name : folder.path}
										>
											{#if folder.location_kind === 'tree'}
												Android storage · managed by system
											{:else if folder.path && !/^content:\/\//i.test(folder.path)}
												{folder.path}
											{:else}
												Managed by Android storage
											{/if}
										</p>
										{#if !folder.available}
											<p class="mt-1 text-[11px] leading-relaxed text-rose-100/75">
												Folder access is unavailable. Re-authorize it or remove it from Sounds.
											</p>
										{/if}
										<div
											class="mt-2 flex flex-wrap items-center gap-x-1.5 gap-y-1 text-[10.5px] text-white/50"
										>
											{#if folderScanActive && folderDiscoveredCount != null}
												<span class="text-fuchsia-100/80">
													{t('collection.folder.scanFound', {
														count: folderDiscoveredCount
													})}
												</span>
											{:else}
												<span>
													{t(
														folder.track_count === 1
															? 'collection.folder.trackCountOne'
															: 'collection.folder.trackCount',
														{ count: folder.track_count }
													)}
												</span>
											{/if}
											{#if folder.analyzed_count > 0 || (folder.unanalyzed_count ?? 0) === 0}
												<span aria-hidden="true" class="text-white/25">·</span>
												<span>
													{t('collection.folder.analyzed', { count: folder.analyzed_count })}
												</span>
											{/if}
											{#if (folder.unanalyzed_count ?? 0) > 0}
												<div class="inline-flex items-center gap-1.5">
													{#if folder.analyzed_count > 0}
														<span aria-hidden="true" class="text-white/25">·</span>
													{/if}
													<span class="text-white/55">
														{t('collection.folder.unanalyzed', {
															count: folder.unanalyzed_count ?? 0
														})}
													</span>
												</div>
											{/if}
											{#if (folder.metadata_probed_count ?? 0) > 0}
												<span aria-hidden="true" class="text-white/25">·</span>
												<span>
													{t('collection.folder.metadata', {
														probed: folder.metadata_probed_count ?? 0
													})}
												</span>
											{/if}
											{#if (folder.metadata_pending_count ?? 0) > 0}
												<span aria-hidden="true" class="text-white/25">·</span>
												<span class="text-white/55">
													{t('collection.folder.metadataPending', {
														count: folder.metadata_pending_count ?? 0
													})}
												</span>
											{/if}
											{#if folder.pending_count > 0}
												<span aria-hidden="true" class="text-white/25">·</span>
												<span class="text-fuchsia-200/80">
													{t('collection.folder.pending', { count: folder.pending_count })}
												</span>
											{/if}
											{#if folder.failed_count > 0}
												<span aria-hidden="true" class="text-white/25">·</span>
												<span class="text-rose-200/80">
													{t('collection.folder.failed', { count: folder.failed_count })}
												</span>
											{/if}
										</div>
									</div>
									<div class="ml-auto flex shrink-0 items-center gap-1 sm:ml-0">
										{#if !folder.available}
											<button
												type="button"
												class={buttonClass('secondary', 'iconSm', 'h-11 w-11 sm:h-9 sm:w-9')}
												onclick={() => void pickCollectionFoldersAction()}
												disabled={folderBusy || collectionPickBusy}
												title="Re-authorize folder access"
												aria-label="Re-authorize {folder.name}"
											>
												<KeyRound class="h-4 w-4" />
											</button>
										{/if}
										<button
											type="button"
											class={buttonClass('ghost', 'iconSm', 'h-11 w-11 sm:h-9 sm:w-9')}
											onclick={() => void rescanCollectionFolderAction(folder)}
											disabled={folderBusy || folderScanActive}
											title="Rescan folder for new and removed files"
											aria-label="Rescan {folder.name}"
										>
											{#if folderBusy || folderScanActive}
												<LoaderCircle class="h-4 w-4 animate-spin" />
											{:else}
												<FolderSearch class="h-4 w-4" />
											{/if}
										</button>
										<button
											type="button"
											class={buttonClass('dangerGhost', 'iconSm', 'h-11 w-11 sm:h-9 sm:w-9')}
											onclick={() => (confirmRemoveFolder = folder)}
											disabled={folderBusy}
											title="Remove folder from Sounds (files stay on disk)"
											aria-label="Remove {folder.name} from Sounds"
										>
											<Trash2 class="h-4 w-4" />
										</button>
									</div>
								</div>
							</li>
						{/each}
					</ul>
				{/if}
			</div>
			<div
				class="shrink-0 space-y-1 border-t border-white/[0.07] px-4 py-2.5 text-[11px] leading-relaxed text-white/40"
			>
				<p>
					On Android, folders are read directly through system storage without copying. Removing a
					folder only updates the library; your files on disk are untouched.
				</p>
				<p>{t('collection.folder.onDemandHint')}</p>
			</div>
		</div>
	</div>
{/if}

<!-- Expanded Now Playing modal: full-screen sheet on mobile, centered dialog on desktop -->
{#if expandedOpen && current}
	<div
		class="fixed inset-0 z-[60] flex items-end justify-center sm:items-center sm:p-4"
		inert={confirmModerateSkip}
	>
		<button
			type="button"
			class="absolute inset-0 cursor-default bg-black/75"
			onclick={() => closeExpandedNowPlaying()}
			aria-label="Close now playing"
		></button>
		<div
			bind:this={expandedDialogEl}
			role="dialog"
			aria-modal="true"
			aria-labelledby="expanded-now-title"
			class="relative flex h-[100dvh] max-h-[100dvh] w-full max-w-4xl flex-col overflow-hidden rounded-none border border-white/12 bg-[#0c0916] shadow-[0_45px_100px_-35px_rgba(0,0,0,0.98)] sm:h-[min(92vh,900px)] sm:max-h-[calc(100dvh-1rem)] sm:rounded-[30px]"
		>
			<NowPlayingBackdrop
				baseUrl={localBaseUrl}
				provider={current.provider}
				sourceId={current.source_id}
				label={current.title}
			/>
			<div class="relative z-10 flex min-h-0 flex-1 flex-col">
				<div
					class="z-20 flex shrink-0 items-start justify-between gap-2 border-b border-white/[0.07] bg-[#0c0916]/90 px-3.5 pt-[max(0.625rem,env(safe-area-inset-top))] pb-2.5 sm:gap-3 sm:border-b-0 sm:bg-transparent sm:px-7 sm:pt-5 sm:pb-0"
				>
					<div class="flex min-w-0 flex-wrap items-center gap-1.5 sm:gap-2">
						<span
							class="inline-flex h-6 items-center gap-1 rounded-full border border-fuchsia-300/20 bg-fuchsia-500/10 px-2 text-[10px] font-bold tracking-[0.14em] text-fuchsia-100 uppercase sm:h-7 sm:gap-1.5 sm:px-2.5 sm:text-[11px]"
						>
							<Radio class="h-3 w-3 sm:h-3.5 sm:w-3.5" />
							Now playing
						</span>
						<span
							class="inline-flex h-6 items-center rounded-full border border-white/[0.08] bg-white/[0.04] px-2 text-[10px] font-semibold text-white/60 sm:h-7 sm:px-2.5 sm:text-[11px]"
						>
							Round {current.round}
						</span>
						<span
							class="inline-flex h-6 items-center rounded-full border border-white/[0.08] bg-white/[0.04] px-2 text-[10px] font-semibold text-white/60 sm:h-7 sm:px-2.5 sm:text-[11px]"
						>
							{providerLabel(current.provider)}
						</span>
					</div>
					<button
						bind:this={expandedCloseEl}
						type="button"
						class="flex h-10 w-10 shrink-0 items-center justify-center rounded-full border border-white/10 bg-white/[0.06] text-white/75 transition hover:bg-white/[0.12] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none sm:h-11 sm:w-11"
						onclick={() => closeExpandedNowPlaying()}
						aria-label="Close now playing"
						title="Close (Escape)"
					>
						<X class="h-4 w-4" />
					</button>
				</div>

				<div
					class="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto overscroll-contain px-3.5 pt-3 pb-[max(0.75rem,env(safe-area-inset-bottom))] sm:gap-4 sm:px-7 sm:pt-4 sm:pb-5"
				>
					{@render playbackErrorBanner('shrink-0')}
					<div class="flex shrink-0 flex-col gap-3 sm:flex-row sm:items-start sm:gap-5">
						<TrackThumb
							baseUrl={localBaseUrl}
							provider={current.provider}
							sourceId={current.source_id}
							label={current.title}
							eager
							class="aspect-square w-20 shrink-0 self-center rounded-2xl text-2xl shadow-[0_30px_60px_-25px_rgba(0,0,0,0.85)] ring-1 ring-white/15 sm:w-36 sm:self-start sm:rounded-[24px] sm:text-4xl lg:w-44"
						/>

						<div class="min-w-0 flex-1">
							<h2
								id="expanded-now-title"
								class="line-clamp-3 text-lg leading-[1.08] font-extrabold tracking-[-0.03em] text-balance [overflow-wrap:anywhere] text-white sm:line-clamp-2 sm:text-2xl lg:text-3xl"
								title={current.title}
							>
								{current.title}
							</h2>
							{#if cleanArtist(current.artist) || current.cached || current.origin}
								<div
									class="mt-1.5 flex flex-wrap items-center gap-x-2 gap-y-1 text-xs sm:mt-2 sm:text-sm"
								>
									{#if cleanArtist(current.artist)}
										<ArtistLink
											artist={current.artist}
											onopen={openArtist}
											class="max-w-full font-semibold text-white/90"
										/>
									{/if}
									<SearchSourceBadges
										cached={Boolean(current.cached)}
										origin={current.origin ?? null}
										local={current.origin === 'folder'}
									/>
								</div>
							{/if}
							<div
								class="mt-1.5 flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-white/55 sm:mt-2 sm:gap-x-2.5 sm:gap-y-1.5 sm:text-sm"
							>
								<Avatar name={current.display_name ?? current.participant ?? 'Guest'} size="sm" />
								<span>
									{current.auto_filled ? 'Auto-filled by' : 'Proposed by'}
									<span class="font-semibold text-white/90">
										{current.display_name ?? 'a guest'}
									</span>
								</span>
								{#if currentIsHost}
									<span
										class="rounded-full border border-fuchsia-300/25 bg-fuchsia-500/10 px-1.5 py-0.5 text-[10px] font-bold tracking-wider text-fuchsia-100 uppercase"
										aria-label={t('settings.host.badgeAria', { label: hostLabelText })}
									>
										{hostLabelText}
									</span>
								{/if}
								{#if current.auto_filled}
									<span
										class="inline-flex items-center gap-1 rounded-full border border-sky-300/20 bg-sky-500/10 px-1.5 py-0.5 text-[10px] font-bold tracking-wide text-sky-100 uppercase"
										title={t('queue.autoFilledTitle')}
									>
										<WandSparkles class="h-2.5 w-2.5" />
										{t('queue.autoFilledBadge')}
									</span>
								{/if}
							</div>
							<TrackStatusBadges
								insight={currentInsight}
								showMetrics
								class="mt-2 sm:mt-2.5"
								onRetryAnalysis={() => void retryAnalysis(current.provider, current.source_id)}
								retrying={isRetryingAnalysis(current.provider, current.source_id)}
							/>
							{#if transitionChipView}
								<div class="mt-2 min-w-0 sm:mt-2.5">
									{@render transitionChip(false)}
								</div>
							{/if}
							{#if currentInsight?.transition?.reasons?.[0]}
								<p
									class="mt-1.5 line-clamp-2 text-xs leading-relaxed text-white/60"
									title={currentInsight.transition.reasons.join(' · ')}
								>
									{currentInsight.transition.reasons.join(' · ')}
								</p>
							{/if}
							{#if analysisDetails}
								<details
									class="group mt-2 rounded-2xl border border-white/[0.07] bg-white/[0.03] px-2.5 py-2 sm:mt-2.5 sm:px-3"
								>
									<summary
										class="flex cursor-pointer list-none items-center justify-between gap-2 text-[11px] font-semibold text-white/65 select-none [&::-webkit-details-marker]:hidden"
									>
										<span class="inline-flex items-center gap-1.5">
											<Activity class="h-3.5 w-3.5 text-sky-200" />
											Track analysis
										</span>
										<ChevronDown class="h-3.5 w-3.5 transition group-open:rotate-180" />
									</summary>
									<div class="mt-2 flex flex-wrap gap-1.5">
										{#each analysisDetails as item (item.label)}
											<span
												class="inline-flex max-w-full min-w-0 items-center gap-1 rounded-full border border-white/[0.08] bg-white/[0.04] px-2 py-0.5 text-[10px] text-white/65"
												title={item.value}
											>
												<span class="shrink-0 font-semibold text-white/40">{item.label}</span>
												<span class="min-w-0 truncate font-mono">{item.value}</span>
											</span>
										{/each}
									</div>
								</details>
							{/if}
						</div>
					</div>

					<div class="mt-2.5 flex shrink-0 flex-col sm:mt-3">
						<div>
							{@render nowWaveform('lg')}
							{#if nowMixMarkers}
								<p
									class="mt-1.5 flex flex-wrap items-center gap-x-1.5 gap-y-0.5 text-[10.5px] leading-relaxed text-white/55"
								>
									<span class="inline-block h-2 w-2 shrink-0 rounded-full {nowMixLegendTone}"
									></span>
									<span>
										Mix {formatDuration(nowMixMarkers.startSecs)}–{formatDuration(
											nowMixMarkers.endSecs
										)} · overlap {nowMixMarkers.overlapSecs.toFixed(1)}s
									</span>
								</p>
							{/if}
							<div class="mt-1.5 flex items-center justify-between gap-3">
								<span class="font-mono text-xs text-white/65 tabular-nums">
									{formatDuration(displayPosition ?? 0)} / {formatDuration(durationSecs)}
								</span>
								<span
									class="inline-flex items-center gap-1.5 text-xs font-semibold {audioState ===
									'playing'
										? 'text-emerald-200'
										: audioState === 'paused'
											? 'text-amber-200'
											: audioState === 'loading'
												? 'text-fuchsia-200'
												: 'text-white/40'}"
								>
									{#if audioState === 'playing'}
										<span class="live-dot h-1.5 w-1.5 rounded-full bg-emerald-400"></span>
										Playing
									{:else if audioState === 'paused'}
										<span class="h-1.5 w-1.5 rounded-full bg-amber-300"></span>
										Paused
									{:else if audioState === 'loading'}
										<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
										{preparingLabel}
									{:else}
										<span class="h-1.5 w-1.5 rounded-full bg-white/25"></span>
										Audio idle
									{/if}
								</span>
							</div>
							{#if !seekable}
								<div class="mt-1.5 text-[11px] text-white/40">
									<span>{seekDisabledReason}</span>
								</div>
							{:else if waveformUnavailable}
								<p class="mt-1.5 text-[11px] text-white/40">
									Waveform unavailable — using a linear seek bar.
								</p>
							{/if}
						</div>

						<div class="mt-3 flex flex-wrap items-center gap-2 sm:mt-4 sm:gap-2.5">
							{#if audioState === 'playing' || audioState === 'paused'}
								<button
									type="button"
									class="bg-accent-gradient flex h-11 w-11 shrink-0 items-center justify-center rounded-full text-white shadow-[0_16px_40px_-12px_rgba(217,70,239,0.8)] transition duration-150 hover:brightness-110 focus-visible:ring-2 focus-visible:ring-fuchsia-300 focus-visible:outline-none active:scale-95 disabled:opacity-50 sm:h-12 sm:w-12"
									onclick={() => void togglePlayback()}
									disabled={audioBusy}
									aria-label={audioState === 'paused' ? 'Resume playback' : 'Pause playback'}
									title={audioState === 'paused' ? 'Resume (Space)' : 'Pause (Space)'}
								>
									{#if audioBusy}
										<LoaderCircle class="h-5 w-5 animate-spin" />
									{:else if audioState === 'paused'}
										<Play class="h-5 w-5 translate-x-[1px] fill-current" />
									{:else}
										<Pause class="h-5 w-5 fill-current" />
									{/if}
								</button>
							{:else if audioState === 'loading'}
								<span
									class="flex h-11 w-11 shrink-0 items-center justify-center rounded-full border border-white/10 bg-white/[0.05] text-fuchsia-200 sm:h-12 sm:w-12"
									title="Audio starts automatically — nothing to press"
								>
									<LoaderCircle class="h-5 w-5 animate-spin" />
								</span>
							{:else}
								<span
									class="flex h-11 w-11 shrink-0 items-center justify-center rounded-full border border-white/10 bg-white/[0.04] text-white/25 sm:h-12 sm:w-12"
									title="Audio starts automatically — nothing to press"
								>
									<Play class="h-5 w-5 translate-x-[1px] fill-current" />
								</span>
							{/if}

							<button
								type="button"
								class={buttonClass(
									'secondary',
									'lg',
									`h-11 px-3.5 text-[13px] sm:h-12 sm:px-5 sm:text-sm ${
										currentLikedByHost
											? 'border-rose-400/40 bg-rose-500/15 text-rose-100 hover:bg-rose-500/25'
											: ''
									}`
								)}
								onclick={() => void toggleLikeCurrent()}
								disabled={likeBusy || !current}
								aria-pressed={currentLikedByHost}
								aria-label={currentLikedByHost ? 'Unlike this track' : 'Like this track'}
								title={currentLikedByHost ? 'Unlike this track' : 'Like this track'}
							>
								<Heart
									class="h-4 w-4 {currentLikedByHost ? 'fill-current' : ''} {likeBusy
										? 'animate-pulse'
										: ''}"
								/>
								{currentLikedByHost ? 'Liked' : 'Like'}
								<span class="font-mono text-xs tabular-nums opacity-75">
									{currentLikeCount}
								</span>
							</button>

							<button
								type="button"
								class={buttonClass(
									'secondary',
									'lg',
									'h-11 px-3.5 text-[13px] sm:h-12 sm:px-5 sm:text-sm'
								)}
								onclick={() => void skipAction()}
								disabled={skipVoteDisabled}
								title={skipVoteActionTitle}
							>
								{#if skipBusy}
									<LoaderCircle class="h-4 w-4 animate-spin" />
								{:else}
									<SkipForward class="h-4 w-4" />
								{/if}
								Skip vote
							</button>

							<button
								type="button"
								class={buttonClass(
									'danger',
									'lg',
									'h-11 px-3.5 text-[13px] sm:h-12 sm:px-5 sm:text-sm'
								)}
								onclick={requestModerateSkip}
								disabled={moderateBusy}
								title="Host override — remove the current track immediately without a vote (Recorded in audit log)"
							>
								{#if moderateBusy}
									<LoaderCircle class="h-4 w-4 animate-spin" />
								{:else}
									<Trash2 class="h-4 w-4" />
								{/if}
								<span class="hidden sm:inline">Remove track</span>
								<span class="sm:hidden">Remove</span>
							</button>

							<button
								type="button"
								class={buttonClass(
									'secondary',
									'lg',
									`h-11 px-3.5 text-[13px] sm:h-12 sm:px-5 sm:text-sm ${
										autoDjEnabled
											? 'border-fuchsia-300/30 bg-fuchsia-500/10 text-fuchsia-100 hover:bg-fuchsia-500/20'
											: ''
									}`
								)}
								aria-pressed={autoDjEnabled}
								aria-label={autoDjEnabled ? 'Turn Auto-DJ off' : 'Turn Auto-DJ on'}
								title={autoDjEnabled
									? 'Auto-DJ is on — turn off automatic mixes and play full tracks'
									: 'Auto-DJ is off — turn on for automatic mixes'}
								disabled={settingsBusy}
								onclick={toggleAutoDj}
							>
								{#if settingsBusy}
									<LoaderCircle class="h-4 w-4 animate-spin" />
								{:else if autoDjEnabled}
									<Sparkles class="h-4 w-4" />
								{:else}
									<PowerOff class="h-4 w-4" />
								{/if}
								Auto-DJ {autoDjEnabled ? 'On' : 'Off'}
							</button>
						</div>

						{@render skipVoteStatus(false)}

						<div
							class="mt-2.5 rounded-2xl border border-white/[0.06] bg-white/[0.03] p-2.5 sm:mt-3 sm:p-3"
						>
							{@render volumeControl('Playback volume', true)}
						</div>
					</div>

					<section
						bind:this={lyricsPanelEl}
						aria-labelledby="expanded-lyrics-title"
						class="shrink-0 scroll-mt-16 rounded-2xl border border-white/[0.08] bg-white/[0.035] p-3.5 sm:p-4"
					>
						<div class="flex shrink-0 flex-wrap items-center justify-between gap-2">
							<button
								type="button"
								id="expanded-lyrics-toggle"
								class="flex min-w-0 flex-1 items-center gap-2.5 rounded-xl text-left focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
								onclick={toggleLyricsExpanded}
								aria-expanded={lyricsExpanded}
								aria-controls="expanded-lyrics-body"
								title={lyricsExpanded ? 'Collapse lyrics' : 'Expand lyrics'}
							>
								<span
									class="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border border-fuchsia-300/20 bg-fuchsia-500/10 text-fuchsia-100"
								>
									<Captions class="h-4 w-4" />
								</span>
								<span class="min-w-0 flex-1">
									<span
										id="expanded-lyrics-title"
										class="block text-sm font-extrabold tracking-tight text-white"
									>
										Lyrics
									</span>
									<span class="mt-0.5 block truncate text-[11px] text-white/60">
										{#if lyricsLoading && lyricsExpanded}
											Looking up lyrics…
										{:else if lyricsError && lyricsExpanded}
											Lyrics unavailable
										{:else if lyrics?.status === 'synced'}
											Synchronized lyrics — click a line to seek
										{:else if lyrics?.status === 'plain'}
											Plain lyrics
										{:else if lyrics?.status === 'instrumental'}
											Instrumental — no lyrics
										{:else if lyrics?.status === 'not_found'}
											No lyrics found
										{:else if !lyricsExpanded}
											Expand to show lyrics
										{:else}
											Powered by {lyrics?.source ?? 'LRCLIB'}
										{/if}
									</span>
								</span>
								<ChevronDown
									class="h-4 w-4 shrink-0 text-white/45 transition {lyricsExpanded
										? 'rotate-180'
										: ''}"
								/>
							</button>
							{#if lyricsExpanded && (lyrics?.status === 'synced' || lyrics?.status === 'plain')}
								<button
									type="button"
									class="flex h-10 w-10 items-center justify-center rounded-full border border-white/10 bg-white/[0.04] text-white/65 transition hover:bg-white/[0.09] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-40 sm:h-8 sm:w-8"
									onclick={() => void ensureLyrics(true)}
									disabled={lyricsLoading}
									aria-label="Refresh lyrics"
									title="Refresh lyrics"
								>
									<RefreshCw class="h-3.5 w-3.5" />
								</button>
							{/if}
						</div>

						<div
							id="expanded-lyrics-body"
							class="mt-2.5 min-h-0 flex-col sm:mt-3 {lyricsExpanded
								? 'flex'
								: 'hidden'} {lyricsExpanded &&
							(lyrics?.status === 'synced' || lyrics?.status === 'plain' || lyricsLoading)
								? 'h-[min(44dvh,380px)] min-h-[220px] sm:h-[min(40dvh,380px)]'
								: ''}"
						>
							{#if lyricsLoading}
								<div class="flex flex-1 items-center justify-center gap-2 text-sm text-white/60">
									<LoaderCircle class="h-4 w-4 animate-spin text-fuchsia-200" />
									Looking up lyrics…
								</div>
							{:else if lyricsError}
								<div
									class="flex flex-1 flex-col items-center justify-center gap-3 px-2 py-4 text-center"
								>
									<p class="text-sm text-white/60">Lyrics unavailable right now.</p>
									<button
										type="button"
										class={buttonClass('secondary', 'sm')}
										onclick={() => void ensureLyrics(true)}
									>
										Retry
									</button>
								</div>
							{:else if lyrics?.status === 'instrumental'}
								<div class="flex flex-1 items-center justify-center px-2 py-4 text-center">
									<p class="text-sm text-white/60">
										This track is instrumental — no lyrics to display.
									</p>
								</div>
							{:else if lyrics?.status === 'not_found'}
								<div class="flex flex-1 items-center justify-center px-2 py-4 text-center">
									<p class="text-sm text-white/60">No lyrics found for this track.</p>
								</div>
							{:else if lyrics?.status === 'synced'}
								<div
									bind:this={lyricsListEl}
									class="relative min-h-0 flex-1 space-y-1 overflow-y-auto overscroll-contain pr-1 select-none [-webkit-touch-callout:none] [-webkit-user-select:none]"
									style="-webkit-user-select: none; -webkit-touch-callout: none; user-select: none;"
									role="region"
									aria-label="Synchronized lyrics"
									onwheel={() => pauseLyricsAutoFollow()}
									ontouchstart={handleLyricsTouchStart}
									ontouchmove={() => pauseLyricsAutoFollow()}
									onpointerdown={handleLyricsPointerDown}
								>
									{#each lyrics.lines as line, index (index)}
										<button
											type="button"
											data-lyric-index={index}
											data-lyric-seek="true"
											class="block w-full rounded-xl px-3 py-2 text-left text-sm leading-relaxed transition select-none [-webkit-touch-callout:none] [-webkit-user-select:none] sm:py-1.5 {index ===
											lyricsActiveIndex
												? 'bg-fuchsia-500/15 font-semibold text-white'
												: 'text-white/55 hover:bg-white/[0.04] hover:text-white/80'} {!line.text.trim()
												? 'opacity-40'
												: ''} {line.time_secs != null && playbackSeekAvailable
												? 'cursor-pointer'
												: 'cursor-default'}"
											style="-webkit-user-select: none; -webkit-touch-callout: none; user-select: none;"
											onpointerdown={preventLyricSelection}
											onmousedown={preventLyricSelection}
											onclick={() => seekToLyricLine(line.time_secs)}
											aria-disabled={line.time_secs == null || !playbackSeekAvailable}
											aria-current={index === lyricsActiveIndex ? 'true' : undefined}
											title={line.time_secs != null && playbackSeekAvailable
												? 'Jump to this line'
												: undefined}
										>
											{line.text.trim() ? line.text : '♪'}
										</button>
									{/each}
								</div>
							{:else if lyrics?.status === 'plain'}
								<div
									bind:this={lyricsListEl}
									class="min-h-0 flex-1 overflow-y-auto overscroll-contain pr-1 text-sm leading-7 text-white/75"
									role="region"
									aria-label="Lyrics"
									onwheel={() => pauseLyricsAutoFollow()}
									ontouchstart={handleLyricsTouchStart}
									ontouchmove={() => pauseLyricsAutoFollow()}
									onpointerdown={handleLyricsPointerDown}
								>
									{#each lyrics.lines as line, index (index)}
										<p class="min-h-[1.25rem]">{line.text}</p>
									{/each}
								</div>
							{:else}
								<div class="flex flex-1 items-center justify-center px-2 py-4 text-center">
									<p class="text-sm text-white/50">
										Lyrics will appear here when a track is playing.
									</p>
								</div>
							{/if}
						</div>

						{#if lyricsExpanded && (lyrics?.status === 'synced' || lyrics?.status === 'plain')}
							<p
								class="mt-2.5 shrink-0 border-t border-white/[0.06] pt-2.5 text-[11px] text-white/55"
							>
								{#if lyrics.track_name}
									{lyrics.track_name}{#if lyrics.artist_name}
										· {lyrics.artist_name}{/if} ·
								{/if}
								Lyrics from {lyrics.source}
							</p>
						{/if}
					</section>
				</div>
			</div>
		</div>
	</div>
{/if}

{#if transitionSheetOpen}
	{#if TransitionSheetLazy}
		<TransitionSheetLazy
			options={transitionOptions}
			loading={transitionOptionsLoading}
			error={transitionOptionsError}
			saving={transitionSaving}
			onclose={closeTransitionSheet}
			onretry={() => void loadTransitionOptions()}
			onselect={(style: string | null) => void selectTransitionOverride(style)}
			{autoDjEnabled}
			autoDjBusy={settingsBusy}
			ontoggleautodj={toggleAutoDj}
			mixMode={appSettings?.mix_mode ?? 'balanced'}
			mixModeBusy={settingsBusy}
			onselectmixmode={(mode: AutoDjMixMode) => void changeMixMode(mode)}
		/>
	{:else}
		<div class="fixed inset-0 z-[75] flex items-end justify-center sm:items-center sm:p-4">
			<button
				type="button"
				class="absolute inset-0 cursor-default bg-black/75"
				onclick={closeTransitionSheet}
				aria-label="Close transition options"
			></button>
			<div
				class="relative flex w-full max-w-lg flex-col items-center gap-3 rounded-t-[28px] border border-white/12 bg-[#0c0916] px-6 py-8 text-center shadow-[0_45px_100px_-35px_rgba(0,0,0,0.98)] sm:rounded-[28px]"
				role="status"
				aria-live="polite"
			>
				{#if transitionSheetLoadFailed}
					<TriangleExclamationPoint class="h-5 w-5 text-rose-200" aria-hidden="true" />
					<p class="text-sm font-semibold text-white/85">Couldn't load transition options</p>
					<div class="flex flex-wrap justify-center gap-2">
						<button
							type="button"
							class={buttonClass('primary', 'sm')}
							onclick={loadTransitionSheet}
						>
							Try again
						</button>
						<button
							type="button"
							class={buttonClass('secondary', 'sm')}
							onclick={closeTransitionSheet}
						>
							Close
						</button>
					</div>
				{:else}
					<LoaderCircle class="h-5 w-5 animate-spin text-fuchsia-200" aria-hidden="true" />
					<p class="text-sm text-white/65">Loading transition options…</p>
				{/if}
			</div>
		</div>
	{/if}
{/if}

{#if notificationCenterOpen}
	{#if NotificationCenterLazy}
		<NotificationCenterLazy
			notificationState={notifications}
			actionBusy={notificationActionBusy}
			onclose={closeNotificationCenter}
			onmarkread={(id: string) => void markNotificationReadAction(id)}
			onmarkallread={() => void markAllNotificationsReadAction()}
			onclear={() => void clearNotificationsAction()}
		/>
	{:else}
		<div
			class="fixed inset-0 z-[75] flex items-start justify-center p-2 pt-[calc(env(safe-area-inset-top)+0.5rem)] sm:justify-end sm:p-4 sm:pt-20 sm:pr-4"
		>
			<button
				type="button"
				class="absolute inset-0 cursor-default bg-black/70"
				onclick={closeNotificationCenter}
				aria-label="Close notifications"
			></button>
			<div
				class="relative flex w-full max-w-[430px] flex-col items-center gap-3 rounded-[26px] border border-white/10 bg-[#14101f] px-6 py-8 text-center shadow-[0_40px_90px_-30px_rgba(0,0,0,0.95)]"
				role="status"
				aria-live="polite"
			>
				{#if notificationCenterLoadFailed}
					<TriangleExclamationPoint class="h-5 w-5 text-rose-200" aria-hidden="true" />
					<p class="text-sm font-semibold text-white/85">Couldn't load notifications</p>
					<div class="flex flex-wrap justify-center gap-2">
						<button
							type="button"
							class={buttonClass('primary', 'sm')}
							onclick={loadNotificationCenter}
						>
							Try again
						</button>
						<button
							type="button"
							class={buttonClass('secondary', 'sm')}
							onclick={closeNotificationCenter}
						>
							Close
						</button>
					</div>
				{:else}
					<LoaderCircle class="h-5 w-5 animate-spin text-fuchsia-200" aria-hidden="true" />
					<p class="text-sm text-white/65">Loading notifications…</p>
				{/if}
			</div>
		</div>
	{/if}
{/if}

<Toasts />

{#if confirmKick}
	<ConfirmDialog
		title="Remove {confirmKick.display_name}?"
		message="They'll be disconnected from the party and their queued tracks will be removed. They can ask to join again later."
		confirmLabel="Remove guest"
		busy={kickBusy}
		onconfirm={() => void confirmKickAction()}
		oncancel={() => {
			if (!kickBusy) confirmKick = null;
		}}
	/>
{/if}

{#if confirmRemoveFolder}
	<ConfirmDialog
		title="Remove {confirmRemoveFolder.name} from Sounds?"
		message="Tracks from this folder leave the library. Your files on disk are not changed."
		confirmLabel="Remove folder"
		busy={removeFolderBusy}
		onconfirm={() => void confirmRemoveFolderAction()}
		oncancel={() => {
			if (!removeFolderBusy) confirmRemoveFolder = null;
		}}
	/>
{/if}

{#if confirmModerateSkip}
	<ConfirmDialog
		title="Remove the current track?"
		message="This force-skips the current track immediately without a vote and records a host override in the audit log."
		confirmLabel="Remove track"
		busy={moderateBusy}
		onconfirm={() => void confirmModerateSkipAction()}
		oncancel={() => {
			if (!moderateBusy) confirmModerateSkip = false;
		}}
	/>
{/if}

{#if confirmRuntimeAction}
	<ConfirmDialog
		title={runtimeConfirmCopy.title}
		message={runtimeConfirmCopy.message}
		confirmLabel={runtimeConfirmCopy.confirmLabel}
		busy={runtimeBusy !== null}
		onconfirm={() => void confirmRuntimeActionNow()}
		oncancel={() => {
			if (!runtimeBusy) confirmRuntimeAction = null;
		}}
	/>
{/if}

{#if confirmHostAccessAction}
	<ConfirmDialog
		title={confirmHostAccessAction === 'rotate'
			? 'Rotate invite link?'
			: 'Revoke all guest sessions?'}
		message={confirmHostAccessAction === 'rotate'
			? 'Old invite links and QR codes will stop working immediately. New links and QR codes will be generated — share them with anyone who still needs to join.'
			: 'Every guest will be signed out and disconnected immediately, and must scan the invite again to rejoin. Queued tracks stay in the party.'}
		confirmLabel={confirmHostAccessAction === 'rotate' ? 'Rotate invite link' : 'Revoke sessions'}
		busy={hostActionBusy === 'rotate' || hostActionBusy === 'revoke'}
		onconfirm={() => void confirmHostAccessActionNow()}
		oncancel={() => {
			if (!hostActionBusy) confirmHostAccessAction = null;
		}}
	/>
{/if}

{#if confirmClearScope}
	<ConfirmDialog
		title={t('settings.storage.clearConfirmTitle', {
			scope: t(CACHE_SCOPE_LABEL_KEYS[confirmClearScope])
		})}
		message="{t(CACHE_SCOPE_HINT_KEYS[confirmClearScope])} {t('settings.storage.clearHint')}"
		confirmLabel={t('settings.storage.clearConfirmAction')}
		busy={storageClearBusy !== null}
		onconfirm={() => void confirmClearCacheAction()}
		oncancel={() => {
			if (storageClearBusy === null) confirmClearScope = null;
		}}
	/>
{/if}

{#if confirmImportMode}
	<ConfirmDialog
		title={confirmImportMode === 'replace'
			? t('settings.storage.importReplaceConfirmTitle')
			: t('settings.storage.importMergeConfirmTitle')}
		message={confirmImportMode === 'replace'
			? t('settings.storage.importReplaceConfirmMessage')
			: t('settings.storage.importMergeConfirmMessage')}
		confirmLabel={t('settings.storage.importConfirmAction')}
		busy={storageImportBusy}
		onconfirm={() => void confirmImportAction()}
		oncancel={() => {
			if (!storageImportBusy) confirmImportMode = null;
		}}
	/>
{/if}
