<script lang="ts">
	import { onMount, tick } from 'svelte';
	import {
		Activity,
		Check,
		Copy,
		Disc3,
		Globe,
		History as HistoryIcon,
		ListMusic,
		LoaderCircle,
		Maximize2,
		Monitor,
		Pause,
		Play,
		PlugZap,
		Plus,
		Power,
		QrCode,
		Radio,
		RefreshCw,
		RotateCw,
		ScrollText,
		Search,
		Settings,
		Share2,
		ShieldCheck,
		SkipForward,
		Sparkles,
		Square,
		Trash2,
		TriangleExclamationPoint,
		UserMinus,
		Users,
		Volume2,
		VolumeX,
		Wifi,
		X,
		type LucideIcon
	} from '@lucide/svelte';
	import {
		approveJoin,
		auditSummary,
		errorMessage,
		formatDuration,
		getAppInfo,
		getCurrentWaveform,
		getPlaybackStatus,
		getPresence,
		getRuntimeStatus,
		getSettings,
		getSnapshot,
		getTrackInsights,
		hostAddTrack,
		kickParticipant,
		makeQrSvg,
		openKioskWindow,
		pausePlayback,
		publicInviteUrl,
		rejectJoin,
		removePendingProposal,
		resumePlayback,
		searchMusicPage,
		searchMusicSuggestions,
		seekPlayback,
		setAutoDjProfile,
		setJoinPolicy,
		setPlaybackVolume,
		setReccobeatsEnabled,
		skipCurrent,
		startParty,
		stopParty,
		subscribePartyEvents,
		type AppInfo,
		type AppSettings,
		type AutoDjProfile,
		type GuestPresence,
		type HistoryEntry,
		type JoinPolicy,
		type MemberView,
		type MusicSearchResult,
		type PartySnapshot,
		type PendingProposalView,
		type PlaybackStatus,
		type RuntimeStatus,
		type TrackInsight,
		type Waveform as WaveformData
	} from '../lib/api';
	import { EYEBROW, ICON_TILE, buttonClass, clamp01 } from '../lib/ui';
	import { toasts } from '../lib/toast.svelte';
	import Avatar from '../lib/components/Avatar.svelte';
	import ConfirmDialog from '../lib/components/ConfirmDialog.svelte';
	import InviteCard from '../lib/components/InviteCard.svelte';
	import NowPlayingBackdrop from '../lib/components/NowPlayingBackdrop.svelte';
	import Toasts from '../lib/components/Toasts.svelte';
	import TrackStatusBadges from '../lib/components/TrackStatusBadges.svelte';
	import TrackThumb from '../lib/components/TrackThumb.svelte';
	import VolumeControl from '../lib/components/VolumeControl.svelte';
	import Waveform from '../lib/components/Waveform.svelte';

	type AudioState = 'playing' | 'paused' | 'loading' | 'idle';
	type Workspace = 'search' | 'share' | 'salon' | 'settings';
	type RightColumnTab = 'queue' | 'history';
	type ProviderFilter = 'all' | 'youtube' | 'soundcloud';
	type RuntimeAction = 'start' | 'stop' | 'restart';
	type ConfirmRuntimeAction = 'stop' | 'restart';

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

	const NAV_ITEMS: { id: Workspace; label: string; icon: LucideIcon }[] = [
		{ id: 'search', label: 'Search', icon: Search },
		{ id: 'share', label: 'Share', icon: Share2 },
		{ id: 'salon', label: 'Room', icon: Users },
		{ id: 'settings', label: 'Settings', icon: Settings }
	];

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

	// -----------------------------------------------------------------------
	// State
	// -----------------------------------------------------------------------

	let snapshot = $state<PartySnapshot | null>(null);
	let runtime = $state<RuntimeStatus | null>(null);
	let playback = $state<PlaybackStatus | null>(null);
	let appInfo = $state<AppInfo | null>(null);
	let appSettings = $state<AppSettings | null>(null);
	let settingsBusy = $state(false);
	let booted = $state(false);
	let booting = $state(true);
	let bootError = $state<string | null>(null);

	let workspace = $state<Workspace>('search');
	let rightTab = $state<RightColumnTab>('queue');
	let mobileQueueOpen = $state(false);
	let mobileQueueCloseEl = $state<HTMLButtonElement | null>(null);
	let isDesktop = $state(typeof window !== 'undefined' ? window.innerWidth >= 1024 : true);
	let expandedOpen = $state(false);
	let expandedCloseEl = $state<HTMLButtonElement | null>(null);
	let expandedDialogEl = $state<HTMLDivElement | null>(null);
	let expandedReturnFocus: HTMLElement | null = null;
	let confirmRuntimeAction = $state<ConfirmRuntimeAction | null>(null);
	let volumeMenuOpen = $state(false);
	let liveMessage = $state('Party Player ready');
	let audioBusy = $state(false);
	let skipBusy = $state(false);
	let actionBusy = $state(false);
	let runtimeBusy = $state<RuntimeAction | null>(null);
	let removingProposalId = $state<string | null>(null);
	let seekBusy = $state(false);
	let scrubValue = $state<number | null>(null);
	let waveform = $state<WaveformData | null>(null);
	let waveformTimer: ReturnType<typeof setInterval> | undefined;
	let showLanInvite = $state(false);

	// Unique search input + Search workspace state
	let query = $state('');
	let submittedQuery = $state('');
	let results = $state<MusicSearchResult[]>([]);
	let nextCursor = $state<string | null>(null);
	let searched = $state(false);
	let searching = $state(false);
	let loadingMore = $state(false);
	let searchError = $state<string | null>(null);
	let providerFilter = $state<ProviderFilter>('all');
	let suggestions = $state<string[]>([]);
	let activeSuggestion = $state(-1);
	let suggestionsOpen = $state(false);
	let searchFocused = $state(false);
	let searchHistory = $state<string[]>([]);
	let knownDurations = $state<Record<string, number>>({});
	let addingKey = $state<string | null>(null);
	let addedKeys = $state<Set<string>>(new Set());
	let suggestTimer: ReturnType<typeof setTimeout> | undefined;
	let suggestSeq = 0;
	let searchSeq = 0;
	let searchInputEl = $state<HTMLInputElement | null>(null);
	let searchWrapEl = $state<HTMLDivElement | null>(null);
	let mainEl = $state<HTMLElement | null>(null);

	// Per-track analysis/cache/transition insights (keyed provider:source_id)
	let trackInsights = $state<Record<string, TrackInsight>>({});

	// Room presence + moderation
	let presence = $state<GuestPresence[]>([]);
	let presenceAvailable = $state(true);
	let confirmKick = $state<MemberView | null>(null);
	let kickBusy = $state(false);

	// TV screen QR codes (generated via makeQrSvg)
	let lanScreenQr = $state<QrState | null>(null);
	let publicScreenQr = $state<QrState | null>(null);
	let lanQrRequestedUrl: string | null = null;
	let publicQrRequestedUrl: string | null = null;

	// Volume, playback anchors, misc
	let volume = $state(1);
	let lastVolume = $state(0.7);
	let volumeDirty = $state(false);
	let volumeTimer: ReturnType<typeof setTimeout> | undefined;
	let volumeCommitSeq = 0;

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

	// -----------------------------------------------------------------------
	// Derived view data
	// -----------------------------------------------------------------------

	const partyName = $derived(snapshot?.party_name?.trim() || 'Party Player');
	const current = $derived(snapshot?.current_playback ?? null);
	const currentInsight = $derived(
		current ? (trackInsights[`${current.provider}:${current.source_id}`] ?? null) : null
	);
	const members = $derived(snapshot?.members ?? []);
	const pendingJoins = $derived(snapshot?.pending_joins ?? []);
	const pendingProposals = $derived(snapshot?.pending_proposals ?? []);
	const history = $derived(snapshot?.history ?? []);
	const joinPolicy = $derived<JoinPolicy>(snapshot?.join_policy ?? 'open');
	const policyHint = $derived(
		POLICIES.find((option) => option.value === joinPolicy)?.hint ?? POLICIES[0].hint
	);
	const policyLabel = $derived(
		POLICIES.find((option) => option.value === joinPolicy)?.label ?? 'Open'
	);
	const guestInfo = $derived(runtime?.guest_running ? runtime.info : null);
	const publicUrl = $derived(
		runtime?.public_invite_url ?? publicInviteUrl(runtime?.info, runtime?.tunnel)
	);
	const partyActive = $derived(Boolean(runtime?.active));
	const usingPublicInvite = $derived(Boolean(publicUrl) && !showLanInvite);
	const displayedInviteUrl = $derived(
		usingPublicInvite ? (publicUrl ?? '') : (guestInfo?.invite_url ?? '')
	);
	const displayedQrSvg = $derived(
		usingPublicInvite
			? (runtime?.public_qr_svg ?? guestInfo?.qr_svg ?? '')
			: (guestInfo?.qr_svg ?? '')
	);
	const localBaseUrl = $derived(guestInfo?.local_url ?? runtime?.info?.local_url ?? '');
	const lanScreenUrl = $derived(guestInfo?.screen_url ?? null);
	const publicScreenUrl = $derived.by(() => {
		if (!publicUrl || !publicUrl.includes('/join#')) return null;
		return publicUrl.replace('/join#', '/screen#');
	});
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
	const waveformUnavailable = $derived(
		Boolean(current) && !waveformLoading && !waveformHasPeaks
	);
	const durationSecs = $derived.by<number | null>(() => {
		if (typeof playback?.duration_secs === 'number' && playback.duration_secs > 0) {
			return playback.duration_secs;
		}
		if (
			waveformForCurrent?.duration_secs != null &&
			Number.isFinite(waveformForCurrent.duration_secs) &&
			waveformForCurrent.duration_secs > 0
		) {
			return waveformForCurrent.duration_secs;
		}
		return null;
	});
	const displayPosition = $derived.by<number | null>(() => {
		if (scrubValue != null) return scrubValue;
		return elapsed;
	});
	const progressPct = $derived(
		displayPosition != null && durationSecs
			? Math.min(100, Math.max(0, (displayPosition / durationSecs) * 100))
			: 0
	);
	const seekable = $derived(
		Boolean(current) &&
			playback?.seekable !== false &&
			durationSecs != null &&
			!(playback?.preparing || audioBusy || skipBusy || awaitingAudio)
	);
	const seekDisabledReason = $derived.by(() => {
		if (!current) return 'Nothing playing';
		if (audioState === 'loading') return 'Seek available once audio starts';
		if (playback?.seekable === false) return 'Seek available once the track finishes downloading';
		if (durationSecs == null) return 'Duration is not known yet';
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
	const queueGroups = $derived.by(() => {
		const groups: Array<{ round: number; items: PendingProposalView[] }> = [];
		for (const proposal of pendingProposals) {
			const round = proposal.round ?? 1;
			const last = groups[groups.length - 1];
			if (!last || last.round !== round) groups.push({ round, items: [proposal] });
			else last.items.push(proposal);
		}
		return groups;
	});

	const liveState = $derived.by<'live' | 'starting' | 'offline' | 'unknown'>(() => {
		if (!runtime) return 'unknown';
		if (runtime.active && runtime.guest_running) return 'live';
		if (runtime.active) return 'starting';
		return 'offline';
	});

	const audioState = $derived.by<AudioState>(() => {
		if (!current) return 'idle';
		if (playback?.playing) return playback.paused ? 'paused' : 'playing';
		if (playback?.preparing || audioBusy || skipBusy || awaitingAudio) return 'loading';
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

	const elapsed = $derived.by<number | null>(() => {
		if (anchorPos == null) return playback?.position_secs ?? null;
		if (!anchorRunning) return anchorPos;
		return anchorPos + Math.max(0, (clockNow - anchorAt) / 1000);
	});

	const fairQueueHint = $derived.by(() => {
		const round = snapshot?.current_round?.number ?? queueGroups[0]?.round ?? null;
		if (round != null) return `Round ${round} · one title per person`;
		return 'One title per person per round';
	});

	const filteredResults = $derived(
		providerFilter === 'all' ? results : results.filter((item) => item.provider === providerFilter)
	);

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
		if (lanScreenUrl) {
			links.push({
				key: 'lan',
				label: 'LAN screen',
				url: lanScreenUrl,
				qr: lanScreenQr?.url === lanScreenUrl ? lanScreenQr.svg : null,
				qrError: lanScreenQr?.url === lanScreenUrl ? lanScreenQr.error : null
			});
		}
		if (publicScreenUrl) {
			links.push({
				key: 'public',
				label: 'Tunnel screen · OpenTunnel',
				url: publicScreenUrl,
				qr: publicScreenQr?.url === publicScreenUrl ? publicScreenQr.svg : null,
				qrError: publicScreenQr?.url === publicScreenUrl ? publicScreenQr.error : null
			});
		}
		return links;
	});

	function presenceLabel(online: boolean, lastSeen: number | null): string {
		if (online) return 'Online';
		if (lastSeen == null) return 'Offline';
		const secs = Math.max(0, Math.round(lastSeen));
		if (secs < 5) return 'Seen just now';
		if (secs < 60) return `Seen ${secs}s ago`;
		const mins = Math.floor(secs / 60);
		if (mins < 60) return `Seen ${mins}m ago`;
		const hours = Math.floor(mins / 60);
		return `Seen ${hours}h ago`;
	}

	function providerLabel(provider: string): string {
		if (provider === 'youtube') return 'YouTube';
		if (provider === 'soundcloud') return 'SoundCloud';
		return provider;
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

	// -----------------------------------------------------------------------
	// Lifecycle
	// -----------------------------------------------------------------------

	$effect(() => {
		if (current) {
			const proposer = current.display_name ? ` by ${current.display_name}` : '';
			liveMessage = `Now playing: ${current.title}${proposer}`;
		} else {
			liveMessage = 'Nothing playing right now';
			expandedOpen = false;
			expandedReturnFocus = null;
		}
	});

	$effect(() => {
		if (expandedOpen) {
			void tick().then(() => expandedCloseEl?.focus());
		}
	});

	$effect(() => {
		const id = current?.playback_id ?? null;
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

	onMount(() => {
		disposed = false;
		const desktopQuery = window.matchMedia('(min-width: 1024px)');
		const syncDesktopLayout = () => {
			isDesktop = desktopQuery.matches;
			if (isDesktop) mobileQueueOpen = false;
		};
		syncDesktopLayout();
		desktopQuery.addEventListener('change', syncDesktopLayout);
		loadSearchHistory();
		void connect();
		const pollTimer = setInterval(() => void pollPlayback(), 3000);
		// Presence arrives over `party://presence`; this low-frequency poll is only a safety net.
		const presenceTimer = setInterval(() => void pollPresence(), 5000);
		void pollPresence();
		const tickTimer = setInterval(() => {
			if (anchorRunning) clockNow = Date.now();
		}, 250);
		return () => {
			disposed = true;
			desktopQuery.removeEventListener('change', syncDesktopLayout);
			clearInterval(pollTimer);
			clearInterval(presenceTimer);
			clearInterval(tickTimer);
			if (awaitTimer) clearTimeout(awaitTimer);
			if (volumeTimer) clearTimeout(volumeTimer);
			if (waveformTimer) clearInterval(waveformTimer);
			if (suggestTimer) clearTimeout(suggestTimer);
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
						if (!disposed) applyPlayback(next);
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
						if (notice.level === 'error') toasts.push('error', notice.message);
						else toasts.push('info', notice.message);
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

	async function bootstrap() {
		booting = true;
		try {
			const [snap, audio, rt, settings, insights] = await Promise.all([
				getSnapshot(),
				getPlaybackStatus(),
				getRuntimeStatus(),
				getSettings().catch(() => null),
				getTrackInsights().catch(() => null)
			]);
			if (disposed) return;
			snapshot = snap;
			applyPlayback(audio);
			runtime = rt;
			if (settings) appSettings = settings;
			if (insights) mergeInsights(insights);
			bootError = null;
			void getAppInfo()
				.then((info) => {
					if (!disposed) appInfo = info;
				})
				.catch(() => {
					// App info is optional diagnostics metadata.
				});
		} catch (err) {
			if (!disposed) bootError = errorMessage(err);
		} finally {
			if (!disposed) {
				booted = true;
				booting = false;
			}
		}
	}

	async function pollPlayback() {
		if (!booted || bootError || polling || audioBusy || skipBusy || document.hidden) return;
		polling = true;
		try {
			const status = await getPlaybackStatus();
			if (!disposed && !bootError) applyPlayback(status);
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

	async function skipAction() {
		if (skipBusy || !current) return;
		skipBusy = true;
		try {
			snapshot = await skipCurrent();
			toasts.info('Skipping this track', 'Fading out and moving on to the next one.');
			void pollPlayback();
		} catch (err) {
			toasts.error("Couldn't skip this track", err);
		} finally {
			skipBusy = false;
		}
	}

	async function seekTo(position: number) {
		if (!current || seekBusy || !seekable) return;
		const target = Math.max(0, durationSecs ? Math.min(position, durationSecs) : position);
		seekBusy = true;
		scrubValue = target;
		try {
			const status = await seekPlayback(target);
			if (!disposed) applyPlayback(status);
		} catch (err) {
			toasts.error("Couldn't move in the track", err);
		} finally {
			scrubValue = null;
			seekBusy = false;
		}
	}

	function onVolumeInput(next: number) {
		volume = clamp01(next);
		volumeDirty = true;
		if (volumeTimer) clearTimeout(volumeTimer);
		volumeTimer = setTimeout(() => {
			volumeTimer = undefined;
			void commitVolume();
		}, 160);
	}

	async function commitVolume() {
		if (volumeTimer) {
			clearTimeout(volumeTimer);
			volumeTimer = undefined;
		}
		const seq = ++volumeCommitSeq;
		volumeDirty = true;
		const target = Math.round(clamp01(volume) * 100) / 100;
		try {
			const status = await setPlaybackVolume(target);
			if (disposed) return;
			applyPlayback(status, { keepVolume: true });
			if (seq === volumeCommitSeq && Math.abs(volume - target) < 0.006) {
				volumeDirty = false;
				volume = clamp01(status.volume);
			}
		} catch (err) {
			if (seq === volumeCommitSeq) volumeDirty = false;
			toasts.error("Couldn't change the volume", err);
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
		void commitVolume();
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

	async function changeAutoDjProfile(profile: AutoDjProfile) {
		if (settingsBusy || appSettings?.auto_dj_profile === profile) return;
		settingsBusy = true;
		try {
			appSettings = await setAutoDjProfile(profile);
			toasts.success(
				'Auto-DJ updated',
				profile === 'smart'
					? 'Smart mix with BPM-aligned cuts enabled.'
					: profile === 'smooth'
						? 'Smooth crossfades only.'
						: 'Auto-DJ disabled.'
			);
		} catch (err) {
			toasts.error("Couldn't update Auto-DJ", err);
		} finally {
			settingsBusy = false;
		}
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
		else await restartPartyAction();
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
			toasts.info('Guest removed from the party', member.display_name);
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

	function selectWorkspace(next: Workspace) {
		if (workspace === next) {
			mobileQueueOpen = false;
			return;
		}
		if (confirmKick && !kickBusy) confirmKick = null;
		mobileQueueOpen = false;
		volumeMenuOpen = false;
		workspace = next;
		void tick().then(() => mainEl?.scrollTo({ top: 0 }));
	}

	function focusSearch() {
		mobileQueueOpen = false;
		void tick().then(() => {
			searchInputEl?.focus();
			searchInputEl?.select();
			if (suggestions.length > 0) suggestionsOpen = true;
		});
	}

	function openMobileQueue() {
		mobileQueueOpen = true;
		void tick().then(() => mobileQueueCloseEl?.focus());
	}

	function openExpandedNowPlaying() {
		mobileQueueOpen = false;
		expandedReturnFocus =
			document.activeElement instanceof HTMLElement ? document.activeElement : null;
		expandedOpen = true;
	}

	function closeExpandedNowPlaying() {
		if (!expandedOpen) return;
		expandedOpen = false;
		const target = expandedReturnFocus;
		expandedReturnFocus = null;
		if (target) void tick().then(() => target.focus());
	}

	function trapExpandedFocus(event: KeyboardEvent) {
		if (!expandedDialogEl) return;
		const focusables = Array.from(
			expandedDialogEl.querySelectorAll<HTMLElement>(
				'button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), a[href], [tabindex]:not([tabindex="-1"])'
			)
		).filter((element) => !element.hasAttribute('hidden'));
		if (focusables.length === 0) {
			event.preventDefault();
			return;
		}
		const first = focusables[0];
		const last = focusables[focusables.length - 1];
		const active = document.activeElement;
		if (event.shiftKey) {
			if (active === first || !expandedDialogEl.contains(active)) {
				event.preventDefault();
				last.focus();
			}
		} else if (active === last) {
			event.preventDefault();
			first.focus();
		}
	}

	function handleGlobalKeydown(event: KeyboardEvent) {
		if (confirmRuntimeAction) {
			if (event.key === 'Escape' && !runtimeBusy) {
				event.preventDefault();
				confirmRuntimeAction = null;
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
			closeSuggestions();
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

	function closeSuggestions() {
		if (suggestTimer) {
			clearTimeout(suggestTimer);
			suggestTimer = undefined;
		}
		suggestSeq += 1;
		suggestions = [];
		activeSuggestion = -1;
		suggestionsOpen = false;
	}

	function resetSearchState() {
		searchSeq += 1;
		loadingMore = false;
		searching = false;
		submittedQuery = '';
		results = [];
		nextCursor = null;
		searched = false;
		searchError = null;
		providerFilter = 'all';
		addedKeys = new Set();
		closeSuggestions();
	}

	function clearSearch() {
		query = '';
		resetSearchState();
		focusSearch();
	}

	function handleQueryInput(event: Event) {
		const value = (event.currentTarget as HTMLInputElement).value;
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
		if (trimmed.length < 2) {
			suggestSeq += 1;
			suggestions = [];
			activeSuggestion = -1;
			suggestionsOpen = false;
			return;
		}
		const seq = ++suggestSeq;
		suggestTimer = setTimeout(() => {
			suggestTimer = undefined;
			void loadSuggestions(trimmed, seq);
		}, 180);
	}

	async function loadSuggestions(value: string, seq: number) {
		try {
			const found = await searchMusicSuggestions(value);
			if (disposed || seq !== suggestSeq || query.trim() !== value) return;
			suggestions = found.slice(0, 8);
			activeSuggestion = -1;
			suggestionsOpen = suggestions.length > 0;
		} catch {
			if (seq === suggestSeq) {
				suggestions = [];
				activeSuggestion = -1;
				suggestionsOpen = false;
			}
		}
	}

	function onSearchKeydown(event: KeyboardEvent) {
		if (event.key === 'Escape') {
			if (suggestionsOpen || suggestions.length > 0) {
				event.preventDefault();
				suggestionsOpen = false;
				activeSuggestion = -1;
			}
			return;
		}
		if (suggestions.length === 0) return;
		if (event.key === 'ArrowDown') {
			event.preventDefault();
			if (!suggestionsOpen) {
				suggestionsOpen = true;
				activeSuggestion = 0;
			} else {
				activeSuggestion = (activeSuggestion + 1) % suggestions.length;
			}
		} else if (event.key === 'ArrowUp') {
			if (!suggestionsOpen) return;
			event.preventDefault();
			activeSuggestion = activeSuggestion <= 0 ? suggestions.length - 1 : activeSuggestion - 1;
		} else if (event.key === 'Enter' && suggestionsOpen && activeSuggestion >= 0) {
			const picked = suggestions[activeSuggestion];
			if (picked) {
				event.preventDefault();
				chooseSuggestion(picked);
			}
		}
	}

	const SEARCH_HISTORY_KEY = 'party-player.search-history';

	function loadSearchHistory() {
		try {
			const raw = localStorage.getItem(SEARCH_HISTORY_KEY);
			const parsed = raw ? JSON.parse(raw) : [];
			searchHistory = Array.isArray(parsed)
				? parsed
						.filter(
							(item): item is string => typeof item === 'string' && item.trim().length > 0
						)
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

	function queueState(
		provider: string,
		sourceId: string
	): 'playing' | 'queued' | 'added' | 'idle' {
		const key = `${provider}:${sourceId}`;
		if (current && current.provider === provider && current.source_id === sourceId) {
			return 'playing';
		}
		if (
			pendingProposals.some(
				(proposal) => proposal.provider === provider && proposal.source_id === sourceId
			)
		) {
			return 'queued';
		}
		return addedKeys.has(key) ? 'added' : 'idle';
	}

	function trackState(item: MusicSearchResult): 'playing' | 'queued' | 'added' | 'idle' {
		return queueState(item.provider, item.source_id);
	}

	function chooseSuggestion(value: string) {
		query = value;
		searchFocused = false;
		closeSuggestions();
		submitSearch();
	}

	function submitSearch() {
		const trimmed = query.trim();
		if (!trimmed) {
			focusSearch();
			return;
		}
		searchFocused = false;
		closeSuggestions();
		selectWorkspace('search');
		void runSearch(trimmed);
	}

	async function runSearch(raw: string) {
		const trimmed = raw.trim();
		if (!trimmed) return;
		const seq = ++searchSeq;
		submittedQuery = trimmed;
		rememberSearch(trimmed);
		searching = true;
		loadingMore = false;
		searchError = null;
		results = [];
		nextCursor = null;
		searched = false;
		providerFilter = 'all';
		addedKeys = new Set();
		void tick().then(() => mainEl?.scrollTo({ top: 0 }));
		try {
			const page = await searchMusicPage(trimmed, null, 12);
			if (disposed || seq !== searchSeq) return;
			results = page.results;
			nextCursor = page.next_cursor;
			searched = true;
			rememberResultDurations(page.results);
		} catch (err) {
			if (disposed || seq !== searchSeq) return;
			searchError = errorMessage(err);
			results = [];
			nextCursor = null;
			searched = true;
		} finally {
			if (seq === searchSeq) searching = false;
		}
	}

	async function loadMore() {
		if (loadingMore || searching || !nextCursor || !submittedQuery) return;
		const seq = searchSeq;
		loadingMore = true;
		try {
			const page = await searchMusicPage(submittedQuery, nextCursor, 12);
			if (disposed || seq !== searchSeq) return;
			results = [...results, ...page.results];
			nextCursor = page.next_cursor;
			rememberResultDurations(page.results);
		} catch {
			// Keep the cursor so the next scroll or button press retries.
		} finally {
			if (seq === searchSeq) loadingMore = false;
		}
	}

	function handleMainScroll(event: Event) {
		if (workspace !== 'search') return;
		const node = event.currentTarget as HTMLElement;
		if (node.scrollHeight - node.scrollTop - node.clientHeight < 240) {
			void loadMore();
		}
	}

	const MAX_PROPOSAL_TITLE_CHARS = 120;

	function truncateProposalTitle(value: string): string {
		const clean = value.replace(/[\u0000-\u001f\u007f]/g, ' ').trim();
		const chars = Array.from(clean);
		if (chars.length === 0) return 'Untitled';
		if (chars.length <= MAX_PROPOSAL_TITLE_CHARS) return chars.join('');
		return `${chars.slice(0, MAX_PROPOSAL_TITLE_CHARS - 1).join('')}…`;
	}

	async function queueTrack(
		provider: string,
		sourceId: string,
		title: string,
		options: { durationSecs?: number | null; errorTitle?: string; successTitle?: string } = {}
	) {
		const key = `${provider}:${sourceId}`;
		if (addingKey) return;
		const state = queueState(provider, sourceId);
		if (state === 'playing' || state === 'queued') {
			toasts.info(state === 'playing' ? 'Already playing' : 'Already in the queue', title);
			return;
		}
		addingKey = key;
		try {
			const proposalTitle = truncateProposalTitle(title);
			const next = await hostAddTrack(provider, sourceId, proposalTitle);
			snapshot = next;
			addedKeys = new Set([...addedKeys, key]);
			if (options.durationSecs != null && options.durationSecs > 0) {
				knownDurations = { ...knownDurations, [key]: options.durationSecs };
			}
			toasts.success(options.successTitle ?? 'Added to the queue', title);
		} catch (err) {
			toasts.error(options.errorTitle ?? "Couldn't add that track", err);
		} finally {
			addingKey = null;
		}
	}

	function addTrack(item: MusicSearchResult) {
		void queueTrack(item.provider, item.source_id, item.title, {
			durationSecs: item.duration_secs
		});
	}

	function replayHistoryEntry(entry: HistoryEntry) {
		void queueTrack(entry.provider, entry.source_id, entry.title, {
			errorTitle: "Couldn't replay that track",
			successTitle: 'Re-added to the queue'
		});
	}

	async function removePendingProposalAction(proposal: PendingProposalView) {
		if (removingProposalId) return;
		removingProposalId = proposal.proposal_id;
		try {
			snapshot = await removePendingProposal(proposal.proposal_id);
			toasts.info('Removed from the queue', proposal.title);
		} catch (err) {
			toasts.error("Couldn't remove that track", err);
		} finally {
			removingProposalId = null;
		}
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

{#snippet nowWaveform(size: 'sm' | 'lg')}
	<Waveform
		peaks={waveformHasPeaks ? waveformPeaks : []}
		progress={progressPct}
		interactive={seekable}
		disabled={!seekable || seekBusy || audioState === 'loading'}
		loading={waveformLoading}
		{size}
		label={seekDisabledReason}
		title={seekDisabledReason}
		onseek={(ratio) => {
			if (durationSecs) void seekTo(ratio * durationSecs);
		}}
	/>
{/snippet}

<div
	class="w-full overflow-hidden"
	style="height: 100vh; height: 100dvh; padding-top: env(safe-area-inset-top); padding-bottom: env(safe-area-inset-bottom);"
>
	<div class="flex h-full min-h-0 min-w-0 flex-col">
		<p class="sr-only" aria-live="polite">{liveMessage}</p>

		<!-- Top persistent bar (wraps to two rows on mobile) -->
		<header
			inert={expandedOpen || mobileQueueOpen}
			class="relative z-30 flex shrink-0 flex-wrap items-center gap-x-3 gap-y-2 border-b border-white/[0.07] bg-[#0a0812] px-3 py-2.5 lg:h-16 lg:flex-nowrap lg:gap-3 lg:px-4 lg:py-0"
		>
			<div class="flex min-w-0 flex-1 items-center gap-2.5 lg:w-[212px] lg:flex-none lg:shrink-0 lg:gap-3">
				<div class="brand-mark">
					<Disc3 class="h-[21px] w-[21px]" strokeWidth={2.2} />
				</div>
				<div class="min-w-0 leading-tight">
					<p class="hidden text-[10px] font-bold tracking-[0.2em] text-white/40 uppercase sm:block">
						Good music, fair turns
					</p>
					<h1
						class="mt-0.5 truncate text-[15px] font-extrabold tracking-tight text-white"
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

			<!-- Unique always-visible search input with live suggestions and local history -->
			<div class="order-3 flex w-full min-w-0 justify-center lg:order-none lg:w-auto lg:flex-1 lg:px-2">
				<div bind:this={searchWrapEl} class="relative w-full max-w-[560px]">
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
							maxlength="200"
							placeholder="Search a song, artist…"
							autocomplete="off"
							spellcheck="false"
							role="combobox"
							aria-label="Search music"
							aria-autocomplete="list"
							aria-controls="master-search-suggestions"
							aria-expanded={(suggestionsOpen && suggestions.length > 0) ||
								(searchFocused && !query.trim() && searchHistory.length > 0)}
							aria-activedescendant={suggestionsOpen && activeSuggestion >= 0
								? `master-search-suggestion-${activeSuggestion}`
								: undefined}
							class="h-10 w-full rounded-2xl border border-white/10 bg-white/[0.05] pl-9 text-sm text-white placeholder:text-white/35 focus:border-fuchsia-300/50 focus:ring-2 focus:ring-fuchsia-400/20 focus:outline-none {query
								? 'pr-10'
								: 'pr-24'}"
							oninput={handleQueryInput}
							onkeydown={onSearchKeydown}
							onfocus={() => {
								searchFocused = true;
								if (suggestions.length > 0) suggestionsOpen = true;
							}}
							onblur={() => {
								setTimeout(() => {
									searchFocused = false;
									suggestionsOpen = false;
								}, 120);
							}}
						/>
						{#if query}
							<button
								type="button"
								class="absolute top-1/2 right-1.5 flex h-7 w-7 -translate-y-1/2 items-center justify-center rounded-full text-white/45 transition hover:bg-white/[0.08] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
								onclick={clearSearch}
								aria-label="Clear search"
								title="Clear search"
							>
								<X class="h-3.5 w-3.5" />
							</button>
						{:else}
							<kbd
								class="pointer-events-none absolute top-1/2 right-2.5 hidden -translate-y-1/2 items-center rounded-md border border-white/10 bg-white/[0.05] px-1.5 py-0.5 font-mono text-[10px] font-semibold text-white/40 sm:inline-flex"
								title="Focus search (Ctrl/Cmd+K or /)"
							>
								Ctrl/Cmd+K
							</kbd>
						{/if}
					</form>

					{#if suggestionsOpen && suggestions.length > 0}
						<ul
							id="master-search-suggestions"
							class="absolute inset-x-0 top-full z-50 mt-2 overflow-hidden rounded-2xl border border-white/10 bg-[#15111f] p-1.5 shadow-[0_24px_60px_-20px_rgba(0,0,0,0.9)]"
							role="listbox"
							aria-label="Search suggestions"
						>
							{#each suggestions as suggestion, index (suggestion)}
								<li
									id="master-search-suggestion-{index}"
									role="option"
									aria-selected={index === activeSuggestion}
								>
									<button
										type="button"
										class="flex w-full items-center gap-2.5 rounded-xl px-3 py-2.5 text-left text-sm text-white/85 transition {index ===
										activeSuggestion
											? 'bg-white/[0.09]'
											: 'hover:bg-white/[0.06]'}"
										onmousedown={(event) => event.preventDefault()}
										onclick={() => chooseSuggestion(suggestion)}
									>
										<Search class="h-3.5 w-3.5 shrink-0 text-white/35" />
										<span class="truncate">{suggestion}</span>
									</button>
								</li>
							{/each}
						</ul>
					{:else if searchFocused && !query.trim() && searchHistory.length > 0}
						<ul
							class="absolute inset-x-0 top-full z-50 mt-2 overflow-hidden rounded-2xl border border-white/10 bg-[#15111f] p-1.5 shadow-[0_24px_60px_-20px_rgba(0,0,0,0.9)]"
							aria-label="Recent searches"
						>
							<li class="px-3 pt-1.5 pb-1 text-[10px] font-bold tracking-[0.16em] text-white/35 uppercase">
								Recent searches
							</li>
							{#each searchHistory as term (term)}
								<li>
									<button
										type="button"
										class="flex w-full items-center gap-2.5 rounded-xl px-3 py-2 text-left text-sm text-white/80 transition hover:bg-white/[0.06]"
										onmousedown={(event) => event.preventDefault()}
										onclick={() => {
											query = term;
											searchFocused = false;
											submitSearch();
										}}
									>
										<Search class="h-3.5 w-3.5 shrink-0 text-white/30" />
										<span class="truncate">{term}</span>
									</button>
								</li>
							{/each}
						</ul>
					{/if}
				</div>
			</div>

			<!-- Compact status pills + mobile queue/history trigger -->
			<div class="flex shrink-0 items-center gap-1.5 sm:gap-2">
				<button
					type="button"
					class="relative inline-flex h-9 w-9 items-center justify-center rounded-full border border-white/10 bg-white/[0.04] text-white/70 transition hover:bg-white/[0.09] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none lg:hidden"
					onclick={openMobileQueue}
					aria-label="Open queue and history"
					aria-controls="queue-history-panel"
					aria-expanded={mobileQueueOpen}
					title="Queue and history"
				>
					<ListMusic class="h-4 w-4" />
					{#if pendingProposals.length > 0}
						<span
							class="absolute -top-1 -right-1 inline-flex h-4 min-w-4 items-center justify-center rounded-full bg-fuchsia-500 px-1 text-[9px] font-bold text-white tabular-nums"
						>
							{pendingProposals.length > 99 ? '99+' : pendingProposals.length}
						</span>
					{/if}
				</button>
				{#if runtime}
					{#if liveState === 'live'}
						<span
							class="inline-flex h-8 items-center gap-2 rounded-full border border-emerald-400/25 bg-emerald-500/10 px-3 text-xs font-semibold text-emerald-100"
							title="The party is live"
						>
							<span class="live-dot h-1.5 w-1.5 rounded-full bg-emerald-400"></span>
							Live
						</span>
					{:else if liveState === 'starting'}
						<span
							class="inline-flex h-8 items-center gap-2 rounded-full border border-amber-300/25 bg-amber-400/10 px-3 text-xs font-semibold text-amber-100"
							title="Opening the guest server"
						>
							<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
							Starting…
						</span>
					{:else}
						<span
							class="inline-flex h-8 items-center gap-2 rounded-full border border-white/[0.08] bg-white/[0.04] px-3 text-xs font-semibold text-white/55"
							title="The party is stopped"
						>
							<span class="h-1.5 w-1.5 rounded-full bg-white/30"></span>
							Offline
						</span>
					{/if}

					{#if runtime.tunnel.active}
						<span
							class="hidden h-8 items-center gap-2 rounded-full border border-sky-400/25 bg-sky-500/10 px-3 text-xs font-semibold text-sky-100 sm:inline-flex"
							title="Reachable from the Internet — OpenTunnel active"
						>
							<Globe class="h-3.5 w-3.5" />
							Internet
						</span>
					{:else}
						<span
							class="hidden h-8 items-center gap-2 rounded-full border border-white/[0.08] bg-white/[0.04] px-3 text-xs font-semibold text-white/55 sm:inline-flex"
							title="Guests on this Wi-Fi can join"
						>
							<Wifi class="h-3.5 w-3.5" />
							Local
						</span>
					{/if}
				{:else if !booted}
					<span class="skeleton h-8 w-16 rounded-full"></span>
					<span class="skeleton hidden h-8 w-24 rounded-full sm:inline-block"></span>
				{:else}
					<span
						class="inline-flex h-8 items-center gap-2 rounded-full border border-white/[0.08] bg-white/[0.04] px-3 text-xs font-semibold text-white/55"
					>
						<span class="h-1.5 w-1.5 rounded-full bg-white/30"></span>
						Offline
					</span>
					<span
						class="hidden h-8 items-center gap-2 rounded-full border border-white/[0.08] bg-white/[0.04] px-3 text-xs font-semibold text-white/55 sm:inline-flex"
					>
						<Wifi class="h-3.5 w-3.5" />
						Local
					</span>
				{/if}
			</div>
		</header>

		<div class="flex min-h-0 flex-1">
			<!-- Left sidebar: desktop navigation + sticky-bottom Invite card -->
			<aside
				inert={expandedOpen || mobileQueueOpen}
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
								</button>
							</li>
						{/each}
					</ul>
				</nav>

				{#if booted}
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
				inert={expandedOpen || mobileQueueOpen}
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
						<div class="min-w-0 flex-1">
					{#if workspace === 'search'}
						<!-- ========================== SEARCH ========================== -->
						<div class="mx-auto w-full max-w-[940px] p-4 sm:p-5 lg:p-7">
							<header class="flex flex-wrap items-end justify-between gap-3">
								<div class="min-w-0">
									<p class={EYEBROW}>Search</p>
									<h2 class="mt-1 text-2xl font-extrabold tracking-tight text-white">Search music</h2>
									{#if submittedQuery}
										<p class="mt-1 text-sm text-white/50">
											Results for
											<span class="font-semibold text-white/85">“{submittedQuery}”</span>
										</p>
									{/if}
								</div>
								{#if submittedQuery}
									<div
										class="flex max-w-full items-center gap-1 overflow-x-auto rounded-full border border-white/[0.07] bg-black/25 p-1"
										role="group"
										aria-label="Filter results by provider"
									>
										{#each PROVIDERS as provider (provider.value)}
											{const count = $derived(
												provider.value === 'all'
													? results.length
													: results.filter((item) => item.provider === provider.value).length
											)}
											<button
												type="button"
												class="inline-flex h-8 items-center gap-1.5 rounded-full px-3 text-xs font-semibold transition duration-150 focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none {providerFilter ===
												provider.value
													? 'bg-accent-gradient text-white shadow-[0_8px_20px_-10px_rgba(217,70,239,0.8)]'
													: 'text-white/55 hover:bg-white/[0.06] hover:text-white'}"
												aria-pressed={providerFilter === provider.value}
												onclick={() => (providerFilter = provider.value)}
											>
												{provider.label}
												<span class="font-mono text-[10px] tabular-nums opacity-70">{count}</span>
											</button>
										{/each}
									</div>
								{/if}
							</header>

							<div class="mt-5">
								{#if searchError && results.length === 0}
									<div
										class="rounded-2xl border border-rose-400/20 bg-rose-500/[0.08] px-4 py-3.5 text-sm leading-relaxed text-rose-100/85"
									>
										<p class="font-semibold">Search failed</p>
										<p class="mt-1 text-xs leading-relaxed text-rose-100/75">{searchError}</p>
										<button
											type="button"
											class={buttonClass('secondary', 'sm', 'mt-3')}
											disabled={searching}
											onclick={() => void runSearch(submittedQuery)}
										>
											{#if searching}
												<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
											{:else}
												<RefreshCw class="h-3.5 w-3.5" />
											{/if}
											Try again
										</button>
									</div>
								{:else if searching && results.length === 0}
									<div class="space-y-2.5" aria-label="Searching">
										{#each [0, 1, 2, 3, 4] as index (index)}
											<div
												class="flex items-center gap-3 rounded-2xl border border-white/[0.05] bg-white/[0.025] p-2 sm:gap-3.5 sm:p-2.5"
											>
												<div class="skeleton h-14 w-14 shrink-0 rounded-2xl sm:h-[68px] sm:w-[68px]"></div>
												<div class="min-w-0 flex-1 space-y-2">
													<div class="skeleton h-4 w-3/4 rounded-full"></div>
													<div class="skeleton h-3 w-1/2 rounded-full"></div>
												</div>
												<div class="skeleton h-9 w-16 shrink-0 rounded-full"></div>
											</div>
										{/each}
									</div>
								{:else if !submittedQuery && !searched}
									<div
										class="flex flex-col items-center justify-center rounded-2xl border border-dashed border-white/10 px-4 py-12 text-center"
									>
										<span
											class="flex h-12 w-12 items-center justify-center rounded-2xl bg-white/[0.05] text-fuchsia-200"
										>
											<Search class="h-5 w-5" />
										</span>
										<h3 class="mt-3 text-base font-bold tracking-tight text-white">
											Find a song for the queue
										</h3>
										<p class="mt-1 max-w-sm text-xs leading-relaxed text-white/45">
											Type a song or artist in the search bar at the top of the window. Suggestions
											appear as you type, and results load here from YouTube and SoundCloud.
										</p>
										<button
											type="button"
											class={buttonClass('primary', 'md', 'mt-4')}
											onclick={focusSearch}
										>
											<Search class="h-4 w-4" />
											Search a track
										</button>
									</div>
								{:else if results.length === 0}
									{#if searched}
										<div
											class="rounded-2xl border border-dashed border-white/10 px-4 py-10 text-center"
										>
											<p class="text-sm font-semibold text-white/75">No results</p>
											<p class="mt-1 text-xs text-white/40">
												Nothing matched “{submittedQuery}”. Try an artist name, a song title or a
												different vibe.
											</p>
											<button
												type="button"
												class={buttonClass('secondary', 'sm', 'mt-4')}
												onclick={focusSearch}
											>
												<Search class="h-3.5 w-3.5" />
												Edit search
											</button>
										</div>
									{/if}
								{:else}
									{#if filteredResults.length === 0}
										<div
											class="rounded-2xl border border-dashed border-white/10 px-4 py-8 text-center"
										>
											<p class="text-sm font-semibold text-white/75">
												No {selectedProviderLabel} results loaded
											</p>
											<p class="mt-1 text-xs text-white/40">
												{nextCursor
													? 'Try another filter or load more results.'
													: 'Try another filter.'}
											</p>
										</div>
									{:else}
										<ul class="space-y-2">
											{#each filteredResults as item (item.provider + ':' + item.source_id)}
												{const key = $derived(item.provider + ':' + item.source_id)}
												{const itemState = $derived(trackState(item))}
												{const busy = $derived(addingKey === key)}
												<li
													class="flex items-center gap-3 rounded-2xl border border-white/[0.05] bg-white/[0.03] p-2 transition hover:border-white/[0.09] hover:bg-white/[0.05] sm:gap-3.5 sm:p-2.5"
												>
													<TrackThumb
														baseUrl={localBaseUrl}
														provider={item.provider}
														sourceId={item.source_id}
														label={item.title}
														class="h-14 w-14 rounded-2xl text-base sm:h-[68px] sm:w-[68px] sm:text-lg"
													/>
													<div class="min-w-0 flex-1">
														<p
															class="line-clamp-2 text-sm leading-snug font-semibold text-white/95"
															title={item.title}
														>
															{item.title}
														</p>
														<p class="mt-1 truncate text-xs text-white/45">
															{#if item.author}{item.author} ·
															{/if}
															{item.duration_secs != null ? formatDuration(item.duration_secs) : '—'}
															·
															<span class="font-semibold text-white/60">
																{providerLabel(item.provider)}
															</span>
														</p>
													</div>
													<button
														type="button"
														class={buttonClass(itemState === 'idle' ? 'primary' : 'success', 'sm')}
														disabled={addingKey != null ||
															itemState === 'playing' ||
															itemState === 'queued'}
														onclick={() => void addTrack(item)}
														aria-label={itemState === 'playing'
															? `${item.title} is playing`
															: itemState === 'queued' || itemState === 'added'
																? `${item.title} is already queued`
																: `Add ${item.title} to queue`}
														title={itemState === 'playing'
															? 'Currently playing'
															: itemState === 'queued' || itemState === 'added'
																? 'Already in the queue'
																: 'Add to the queue'}
													>
														{#if busy}
															<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
														{:else if itemState !== 'idle'}
															<Check class="h-3.5 w-3.5" />
														{:else}
															<Plus class="h-3.5 w-3.5" />
														{/if}
														{itemState === 'playing'
															? 'Playing'
															: itemState === 'queued'
																? 'Queued'
																: itemState === 'added'
																	? 'Added'
																	: 'Add'}
													</button>
												</li>
											{/each}
										</ul>
									{/if}

									{#if nextCursor}
										<div class="mt-4 flex justify-center">
											<button
												type="button"
												class={buttonClass('secondary', 'sm')}
												disabled={loadingMore}
												onclick={() => void loadMore()}
											>
												{#if loadingMore}
													<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
												{/if}
												{loadingMore ? 'Loading…' : 'Load more'}
											</button>
										</div>
									{/if}
								{/if}
							</div>
						</div>
					{:else if workspace === 'share'}
						<!-- =========================== SHARE =========================== -->
						<div class="mx-auto w-full max-w-[980px] space-y-5 p-4 sm:p-5 lg:p-7">
							<header>
								<p class={EYEBROW}>Share</p>
								<h2 class="mt-1 text-2xl font-extrabold tracking-tight text-white">
									Party access &amp; TV screen
								</h2>
								<p class="mt-1 text-sm text-white/50">
									Runtime controls, network status and read-only TV screen links. The guest invite
									QR and copy button live in the left sidebar on desktop and appear below on mobile.
								</p>
							</header>

							{#if booted}
								<div class="lg:hidden">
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

							<!-- Runtime actions + network status -->
							<section aria-labelledby="share-runtime-title" class="panel rounded-[28px] p-4 sm:p-5 lg:p-6">
								<div class="flex flex-wrap items-start justify-between gap-3">
									<div class="min-w-0">
										<p class={EYEBROW}>Runtime</p>
										<h2
											id="share-runtime-title"
											class="mt-1 text-xl font-extrabold tracking-tight text-white"
										>
											Party runtime
										</h2>
										<p class="mt-1.5 max-w-lg text-xs leading-relaxed text-white/50">
											Starting the party opens the local guest server, mDNS address and the
											OpenTunnel internet route together. Stopping closes guest access.
										</p>
									</div>
									<span
										class="inline-flex h-8 items-center gap-2 rounded-full border px-3 text-xs font-semibold {liveState ===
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
								</div>
								<div class="mt-4 flex flex-wrap items-center gap-2">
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
								</div>

								<div class="mt-4 grid gap-2.5 sm:grid-cols-2">
									<div
										class="flex items-start gap-3 rounded-2xl border border-white/[0.06] bg-white/[0.025] px-3.5 py-2.5"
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
										class="flex items-start gap-3 rounded-2xl border border-white/[0.06] bg-white/[0.025] px-3.5 py-2.5"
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
										class="mt-3 rounded-2xl border border-rose-400/20 bg-rose-500/[0.08] px-3.5 py-2.5 text-xs leading-relaxed text-rose-100/85"
									>
										{runtime.error}
									</p>
								{/if}
							</section>

							<!-- TV screen -->
							<section aria-labelledby="share-tv-title" class="panel rounded-[28px] p-4 sm:p-5 lg:p-6">
								<div class="flex flex-wrap items-start justify-between gap-3">
									<div>
										<p class={EYEBROW}>TV screen</p>
										<h2
											id="share-tv-title"
											class="mt-1 text-xl font-extrabold tracking-tight text-white"
										>
											Party screen
										</h2>
									</div>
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
								</div>
								<p class="mt-2 max-w-2xl text-xs leading-relaxed text-white/50">
									Show the read-only TV screen on a second display or any TV browser. The read-only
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
										class="mt-4 rounded-2xl border border-dashed border-white/10 px-4 py-6 text-center text-xs text-white/45"
									>
										Start the party to generate the LAN and OpenTunnel TV screen links and QR codes.
									</div>
								{:else}
									<div class="mt-4 space-y-3">
										{#each tvLinks as link (link.key)}
											<div
												class="flex flex-col gap-3 rounded-2xl border border-white/[0.07] bg-white/[0.03] p-3 sm:flex-row sm:items-center sm:gap-4 sm:p-3.5"
											>
												<div class="qr-frame mx-auto w-28 shrink-0 rounded-2xl bg-white p-2 sm:mx-0 sm:w-24 xl:w-28">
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
														<p class="flex items-center gap-1.5 text-xs font-semibold text-white/80">
															{#if link.key === 'public'}
																<Globe class="h-3.5 w-3.5 text-sky-200" />
															{:else}
																<Wifi class="h-3.5 w-3.5 text-white/45" />
															{/if}
															{link.label}
														</p>
														<button
															type="button"
															class={buttonClass(link.key === 'public' ? 'sky' : 'secondary', 'xs')}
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
					{:else if workspace === 'salon'}
						<!-- ============================ ROOM ============================ -->
						<div class="mx-auto w-full max-w-[940px] space-y-5 p-4 sm:p-5 lg:p-7">
							<header class="flex flex-wrap items-end justify-between gap-3">
								<div>
									<p class={EYEBROW}>Room</p>
									<h2 class="mt-1 text-2xl font-extrabold tracking-tight text-white">Who's here</h2>
									<p class="mt-1 text-sm text-white/50">
										{members.length}
										{members.length === 1 ? 'member' : 'members'} ·
										{onlineCount} online
									</p>
								</div>
								<span
									class="inline-flex items-center gap-2 rounded-full border border-white/[0.07] bg-white/[0.04] px-3 py-1.5 text-xs font-semibold text-white/60"
								>
									Joining: {policyLabel}
								</span>
							</header>

							{#if pendingJoins.length > 0}
								<section
									aria-label="Pending joins"
									class="rounded-2xl border border-amber-300/20 bg-amber-400/[0.07] p-3.5"
								>
									<div class="flex items-center justify-between gap-2 px-1">
										<p class="text-[11px] font-bold tracking-[0.14em] text-amber-100/85 uppercase">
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
												<span class="min-w-0 flex-1 truncate text-sm font-semibold text-amber-50">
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
							<section aria-labelledby="salon-policy-title" class="panel rounded-[28px] p-4 sm:p-5 lg:p-6">
								<div class="flex items-center gap-3">
									<span class="{ICON_TILE} text-fuchsia-200">
										<ShieldCheck class="h-5 w-5" />
									</span>
									<div class="min-w-0">
										<h3
											id="salon-policy-title"
											class="text-base font-extrabold tracking-tight text-white"
										>
											Join policy
										</h3>
										<p class="mt-0.5 text-xs text-white/45">Who is allowed to join the party.</p>
									</div>
								</div>
								<div
									class="mt-4 grid grid-cols-1 gap-1 rounded-2xl border border-white/[0.07] bg-black/25 p-1 sm:grid-cols-3"
									role="radiogroup"
									aria-label="Who can join"
								>
									{#each POLICIES as option (option.value)}
										<button
											type="button"
											role="radio"
											aria-checked={joinPolicy === option.value}
											class="min-h-10 rounded-xl px-2 py-2 text-xs leading-tight font-semibold transition duration-150 focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-50 {joinPolicy ===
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
								<p class="mt-2.5 text-xs leading-relaxed text-white/50">{policyHint}</p>
							</section>

							<!-- Presence & moderation -->
							<section aria-labelledby="salon-members-title" class="panel rounded-[28px] p-4 sm:p-5 lg:p-6">
								<div class="flex items-center gap-3">
									<span class="{ICON_TILE} text-violet-200">
										<Users class="h-5 w-5" />
									</span>
									<div class="min-w-0">
										<h3
											id="salon-members-title"
											class="text-base font-extrabold tracking-tight text-white"
										>
											In the room
										</h3>
										<p class="mt-0.5 text-xs text-white/45">
											Live presence · disconnected guests disappear after 60s.
										</p>
									</div>
								</div>

								{#if presenceRows.length === 0}
									<div
										class="mt-4 rounded-2xl border border-dashed border-white/10 px-4 py-6 text-center"
									>
										<p class="text-sm font-semibold text-white/80">No one in the room yet</p>
										<p class="mt-1 text-xs leading-relaxed text-white/45">
											Share the invite QR from the left sidebar and guests will appear here the
											moment they join.
										</p>
									</div>
								{:else}
									<ul class="mt-4 space-y-2">
										{#each presenceRows as row (row.member.participant)}
											<li
												class="rise-in flex flex-wrap items-center gap-3 rounded-2xl border border-white/[0.05] bg-white/[0.03] px-3.5 py-3"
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
												<div class="min-w-[140px] flex-1">
													<div class="flex flex-wrap items-center gap-1.5">
														<p class="truncate text-sm font-semibold text-white/90">
															{row.member.display_name}
														</p>
														{#if row.isHost}
															<span
																class="rounded-full border border-fuchsia-300/25 bg-fuchsia-500/10 px-1.5 py-0.5 text-[10px] font-bold tracking-wider text-fuchsia-100 uppercase"
															>
																Host
															</span>
														{/if}
													</div>
													<div class="mt-1 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[11px]">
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
									class="mt-4 rounded-2xl border border-white/[0.06] bg-white/[0.02] px-3.5 py-3 text-xs leading-relaxed text-white/45"
								>
									<span class="font-semibold text-white/70">Sliding rounds:</span> one title per
									participant per round, ordered by BPM/style compatibility and anchored on the previous
									round. Newcomers join the current round ahead of future rounds.
								</p>
							</section>
						</div>
					{:else}
						<!-- =========================== SETTINGS =========================== -->
						<div class="mx-auto w-full max-w-[900px] space-y-5 p-4 sm:p-5 lg:p-7">
							<header>
								<p class={EYEBROW}>Settings</p>
								<h2 class="mt-1 text-2xl font-extrabold tracking-tight text-white">Settings</h2>
								<p class="mt-1 text-sm text-white/50">Playback, audio health and recent activity.</p>
							</header>

							<!-- Playback volume + Auto-DJ -->
							<section
								aria-labelledby="settings-playback-title"
								class="panel rounded-[28px] p-4 sm:p-5 lg:p-6"
							>
								<div class="flex items-center gap-3">
									<span class="{ICON_TILE} text-fuchsia-200">
										<Volume2 class="h-5 w-5" />
									</span>
									<div class="min-w-0">
										<h3
											id="settings-playback-title"
											class="text-base font-extrabold tracking-tight text-white"
										>
											Master volume
										</h3>
										<p class="mt-0.5 text-xs text-white/45">
											Output level for playback — also available in the Now Playing controls.
										</p>
									</div>
								</div>
								<div class="mt-4 rounded-2xl border border-white/[0.06] bg-white/[0.03] p-3.5">
									{@render volumeControl('Master volume', true)}
								</div>

								<div
									class="mt-3 rounded-2xl border border-white/[0.06] bg-white/[0.02] p-4"
								>
									<div class="flex items-start gap-3">
										<span
											class="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border border-fuchsia-400/20 bg-fuchsia-500/10 text-fuchsia-200"
										>
											<Sparkles class="h-4 w-4" />
										</span>
										<div class="min-w-0">
											<p class="text-sm font-semibold text-white/90">Auto-DJ</p>
											<p class="mt-1 text-xs leading-relaxed text-white/50">
												Smart mix cuts long intros/outros on reliable downbeats, crossfades BPM-compatible
												tracks and orders each round for a smooth handoff.
											</p>
										</div>
									</div>
									<div
										class="mt-3 grid grid-cols-3 gap-1 rounded-xl border border-white/[0.07] bg-black/25 p-1"
										role="group"
										aria-label="Auto-DJ mode"
									>
										{#each [{ value: 'off', label: 'Off' }, { value: 'smooth', label: 'Smooth' }, { value: 'smart', label: 'Smart' }] as option (option.value)}
											<button
												type="button"
												class="rounded-lg px-2 py-2 text-xs font-semibold transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-50 {(appSettings?.auto_dj_profile ??
													'smart') === option.value
													? 'bg-accent-gradient text-white shadow-[0_8px_24px_-10px_rgba(217,70,239,0.8)]'
													: 'text-white/55 hover:bg-white/[0.06] hover:text-white'}"
												aria-pressed={(appSettings?.auto_dj_profile ?? 'smart') === option.value}
												disabled={settingsBusy}
												onclick={() => void changeAutoDjProfile(option.value as AutoDjProfile)}
											>
												{option.label}
											</button>
										{/each}
									</div>
									<p class="mt-2 text-[11px] leading-relaxed text-white/45">
										{#if appSettings?.auto_dj_profile === 'off'}
											Auto-DJ disabled: tracks play in full with standard fades.
										{:else if appSettings?.auto_dj_profile === 'smooth'}
											Smooth: beat-aligned fades/crossfades without intro or aggressive outro cuts.
										{:else}
											Smart: intro/outro cuts up to 60 s or 40% of the track on trusted downbeats, with
											automatic fallback when analysis is unavailable.
										{/if}
									</p>
									<div
										class="mt-3 flex items-center justify-between gap-3 border-t border-white/[0.06] pt-3"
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
											class="relative h-7 w-12 shrink-0 rounded-full border transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-50 {appSettings?.reccobeats_enabled ??
											true
												? 'border-emerald-300/30 bg-emerald-400/30'
												: 'border-white/10 bg-white/[0.06]'}"
											disabled={settingsBusy || !appSettings}
											onclick={() => void toggleReccoBeats()}
											title="Enable or disable ReccoBeats catalogue enrichment"
										>
											<span
												class="absolute top-1/2 h-5 w-5 -translate-y-1/2 rounded-full bg-white shadow transition-all {appSettings?.reccobeats_enabled ??
												true
													? 'left-6'
													: 'left-1'}"
											></span>
										</button>
									</div>
								</div>
							</section>

							<!-- Audio diagnostics -->
							<section aria-labelledby="settings-audio-title" class="panel rounded-[28px] p-4 sm:p-5 lg:p-6">
								<div class="flex items-center gap-3">
									<span class="{ICON_TILE} text-sky-200">
										<Activity class="h-5 w-5" />
									</span>
									<div class="min-w-0">
										<h3
											id="settings-audio-title"
											class="text-base font-extrabold tracking-tight text-white"
										>
											Audio diagnostics
										</h3>
										<p class="mt-0.5 text-xs text-white/45">Live state of the playback engine.</p>
									</div>
								</div>

								<dl class="mt-4 grid grid-cols-2 gap-2.5 xl:grid-cols-4">
									<div class="rounded-2xl border border-white/[0.06] bg-white/[0.03] px-3.5 py-3">
										<dt class="text-[10px] font-semibold tracking-[0.14em] text-white/40 uppercase">
											Audio state
										</dt>
										<dd class="mt-1 text-sm font-semibold text-white/85">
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
									<div class="rounded-2xl border border-white/[0.06] bg-white/[0.03] px-3.5 py-3">
										<dt class="text-[10px] font-semibold tracking-[0.14em] text-white/40 uppercase">
											Position
										</dt>
										<dd class="mt-1 font-mono text-sm text-white/85 tabular-nums">
											{formatDuration(elapsed ?? playback?.position_secs ?? null)}
										</dd>
									</div>
									<div class="rounded-2xl border border-white/[0.06] bg-white/[0.03] px-3.5 py-3">
										<dt class="text-[10px] font-semibold tracking-[0.14em] text-white/40 uppercase">
											Duration
										</dt>
										<dd class="mt-1 font-mono text-sm text-white/85 tabular-nums">
											{formatDuration(durationSecs)}
										</dd>
									</div>
									<div class="rounded-2xl border border-white/[0.06] bg-white/[0.03] px-3.5 py-3">
										<dt class="text-[10px] font-semibold tracking-[0.14em] text-white/40 uppercase">
											XRUNs
										</dt>
										<dd class="mt-1 font-mono text-sm text-white/85 tabular-nums">
											{playback ? (playback.xruns ?? 0) : '—'}
										</dd>
									</div>
								</dl>
								{#if playback?.preparing}
									<p class="mt-3 text-xs leading-relaxed text-white/50">
										{preparingLabel}
										{#if playback.prepare_bytes}
											<span class="text-white/30"> · </span>
											{(playback.prepare_bytes / 1_048_576).toFixed(1)} MB downloaded
										{/if}
									</p>
								{/if}
								<p class="mt-3 text-xs leading-relaxed text-white/40">
									XRUNs count audio underruns and overruns since startup. Current output volume:
									<span class="font-mono text-white/70 tabular-nums">
										{Math.round(clamp01(volume) * 100)}%
									</span>
									.
								</p>
							</section>

							<!-- System integration -->
							<section aria-label="System integration" class="panel rounded-[28px] p-4 sm:p-5 lg:p-6">
								<div class="flex items-start gap-3">
									<span class="{ICON_TILE} text-emerald-200">
										<Radio class="h-5 w-5" />
									</span>
									<div class="min-w-0">
										<p class="text-sm font-semibold text-white/90">
											Media keys / MPRIS enabled when available
										</p>
										<p class="mt-1 text-xs leading-relaxed text-white/50">
											Hardware media keys and desktop media controls work automatically when the
											operating system supports them.
										</p>
									</div>
								</div>
							</section>

							<!-- Audit activity log -->
							<section aria-labelledby="settings-audit-title" class="panel rounded-[28px] p-4 sm:p-5 lg:p-6">
								<div class="flex items-center justify-between gap-3">
									<div class="flex items-center gap-3">
										<span class="{ICON_TILE} text-violet-200">
											<ScrollText class="h-5 w-5" />
										</span>
										<div class="min-w-0">
											<h3
												id="settings-audit-title"
												class="text-base font-extrabold tracking-tight text-white"
											>
												Activity log
											</h3>
											<p class="mt-0.5 text-xs text-white/45">Recent party events, newest first.</p>
										</div>
									</div>
									<span
										class="inline-flex h-7 shrink-0 items-center rounded-full border border-white/[0.08] bg-white/[0.04] px-2.5 text-[11px] font-semibold text-white/55 tabular-nums"
									>
										{auditEntries.length}
									</span>
								</div>

								{#if auditEntries.length === 0}
									<div
										class="mt-4 rounded-2xl border border-dashed border-white/10 px-4 py-5 text-center text-xs text-white/40"
									>
										Nothing has happened yet.
									</div>
								{:else}
									<ol
										class="mt-4 max-h-72 space-y-0.5 overflow-y-auto rounded-2xl border border-white/[0.06] bg-black/20 p-2"
									>
										{#each auditEntries as entry (entry.sequence)}
											<li class="flex items-start gap-2.5 rounded-xl px-2 py-2">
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
							</section>

							<!-- App info -->
							<section
								aria-label="App information"
								class="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-white/[0.06] bg-white/[0.025] px-4 py-3.5"
							>
								<div class="flex min-w-0 items-center gap-2.5">
									<Disc3 class="h-4 w-4 shrink-0 text-white/40" />
									<span class="truncate text-sm font-medium text-white/75">
										{appInfo?.name || 'Party Player'}
									</span>
								</div>
								{#if appInfo}
									<span class="shrink-0 font-mono text-[11px] text-white/40">
										v{appInfo.version} · {appInfo.target}
									</span>
								{:else}
									<span class="skeleton h-4 w-24 shrink-0 rounded-full"></span>
								{/if}
							</section>
						</div>
					{/if}
						</div>
						<!-- Compact Now Playing dock: full-height artwork, expanded-size waveform -->
						<div class="sticky bottom-0 z-20 border-t border-white/[0.07] bg-[#090711] px-2.5 py-2 sm:px-3 sm:py-2.5 lg:px-5">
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
									<div class="relative z-10 flex items-stretch gap-2.5 p-2.5 sm:gap-3 sm:p-3">
										<button
											type="button"
											class="flex shrink-0 self-stretch rounded-2xl transition hover:brightness-110 focus-visible:ring-2 focus-visible:ring-fuchsia-300 focus-visible:outline-none"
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
												class="h-full min-h-[72px] w-24 rounded-2xl text-xl ring-1 ring-white/15 sm:min-h-[88px] sm:w-24 sm:text-2xl lg:min-h-[104px] lg:w-28"
											/>
										</button>

										<div class="flex min-w-0 flex-1 flex-col justify-center gap-2">
											<div class="flex flex-wrap items-center gap-x-3 gap-y-2">
												<div class="min-w-[7.5rem] flex-1">
													<div class="flex min-w-0 items-center gap-2">
														<p
															class="truncate text-[15px] leading-tight font-extrabold tracking-tight text-white"
															title={current.title}
														>
															{current.title}
														</p>
														<span
															class="hidden shrink-0 items-center rounded-full border border-white/[0.08] bg-white/[0.05] px-2 py-0.5 text-[10px] font-semibold text-white/60 sm:inline-flex"
														>
															{providerLabel(current.provider)}
														</span>
														<span
															class="hidden shrink-0 items-center rounded-full border border-white/[0.08] bg-white/[0.05] px-2 py-0.5 text-[10px] font-semibold text-white/60 xl:inline-flex"
														>
															Round {current.round}
														</span>
													</div>
													<p class="mt-0.5 truncate text-[11.5px] text-white/55">
														Proposed by
														<span class="font-semibold text-white/85">
															{current.display_name ?? 'a guest'}
														</span>
														<span class="text-white/25"> · </span>
														<span
															class={audioState === 'playing'
																? 'text-emerald-200'
																: audioState === 'paused'
																	? 'text-amber-200'
																	: audioState === 'loading'
																		? 'text-fuchsia-200'
																		: 'text-white/45'}
														>
															{#if audioState === 'playing'}Playing{:else if audioState === 'paused'}Paused{:else if audioState === 'loading'}{preparingLabel}{:else}Audio idle{/if}
														</span>
													</p>
													<TrackStatusBadges
														insight={currentInsight}
														showMetrics
														showTransition
														compact
														class="mt-1.5"
													/>
												</div>

												<div class="flex shrink-0 items-center gap-1 sm:gap-1.5">
													<button
														type="button"
														class="bg-accent-gradient flex h-9 w-9 shrink-0 items-center justify-center rounded-full text-white shadow-[0_10px_24px_-12px_rgba(217,70,239,0.8)] transition duration-150 hover:brightness-110 focus-visible:ring-2 focus-visible:ring-fuchsia-300 focus-visible:outline-none active:scale-95 disabled:pointer-events-none disabled:opacity-40 sm:h-10 sm:w-10"
														onclick={() => void togglePlayback()}
														disabled={audioBusy || (audioState !== 'playing' && audioState !== 'paused')}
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
														class={buttonClass('secondary', 'sm', 'px-2 sm:px-3')}
														onclick={() => void skipAction()}
														disabled={skipBusy}
														title="Skip this track (S)"
														aria-label="Skip this track"
													>
														{#if skipBusy}
															<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
														{:else}
															<SkipForward class="h-3.5 w-3.5" />
														{/if}
														<span class="hidden xl:inline">Skip</span>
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
																class="absolute top-full right-0 z-50 mt-2 w-56 rounded-2xl border border-white/10 bg-[#15111f] p-3 shadow-[0_24px_60px_-20px_rgba(0,0,0,0.95)]"
															>
																{@render volumeControl('Playback volume', true)}
															</div>
														{/if}
													</div>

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
											</div>

											<div class="flex items-center gap-2 sm:gap-2.5">
												<div class="min-w-0 flex-1">
													{@render nowWaveform('lg')}
												</div>
												<span
													class="shrink-0 font-mono text-[9.5px] whitespace-nowrap text-white/65 tabular-nums sm:text-[10.5px]"
												>
													{formatDuration(displayPosition ?? 0)} / {formatDuration(durationSecs)}
												</span>
												{#if waveformLoading}
													<span class="hidden shrink-0 text-[10px] font-medium text-white/40 xl:inline">
														Analyzing…
													</span>
												{:else if waveformUnavailable}
													<span
														class="hidden shrink-0 text-[10px] font-medium text-white/40 xl:inline"
														title={waveform?.error ?? 'Waveform unavailable — using a linear progress bar'}
													>
														Linear bar
													</span>
												{/if}
											</div>

											{#if audioState === 'loading'}
												<div class="flex items-center gap-2">
													<LoaderCircle class="h-3 w-3 shrink-0 animate-spin text-fuchsia-200" />
													<span class="min-w-0 truncate text-[10.5px] font-semibold text-white/65">
														{preparingLabel}
													</span>
													<div class="relative h-1 min-w-[60px] flex-1 overflow-hidden rounded-full bg-white/[0.1]">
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
							{:else}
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
											<p class="text-sm font-bold text-white/90">The party is taking a quick break</p>
											<p class="mt-0.5 truncate text-[11.5px] text-white/50">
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
											<p class="mt-0.5 truncate text-[11.5px] text-white/50">
												<span class="font-semibold text-white/75">{pendingProposals[0].title}</span>
												by {pendingProposals[0].display_name} starts automatically.
											</p>
										</div>
									{:else}
										<span
											class="flex h-11 w-11 shrink-0 items-center justify-center rounded-2xl border border-white/10 bg-white/[0.04] text-white/65"
										>
											<Search class="h-5 w-5" />
										</span>
										<div class="min-w-0 flex-1">
											<p class="text-sm font-bold text-white/90">Waiting for the first track</p>
											<p class="mt-0.5 truncate text-[11.5px] text-white/50">
												Search a song above or let a guest queue one — playback starts automatically.
											</p>
										</div>
										<button
											type="button"
											class={buttonClass('secondary', 'sm')}
											onclick={focusSearch}
										>
											<Search class="h-3.5 w-3.5" />
											Search
										</button>
									{/if}
								</section>
							{/if}
						</div>
					</div>

				{/if}
			</main>

			<!-- Mobile backdrop for the queue/history slide-over -->
			{#if mobileQueueOpen}
				<button
					type="button"
					class="fixed inset-0 z-40 bg-black/70 lg:hidden"
					onclick={() => (mobileQueueOpen = false)}
					aria-label="Close queue and history"
				></button>
			{/if}

			<!-- Right column: full-height on desktop, slide-over on mobile -->
			<aside
				id="queue-history-panel"
				aria-label="Queue and playback history"
				inert={expandedOpen || (!isDesktop && !mobileQueueOpen)}
				aria-hidden={expandedOpen || (!isDesktop && !mobileQueueOpen) ? 'true' : undefined}
				class="fixed inset-y-0 right-0 z-50 flex w-[92vw] max-w-[360px] flex-col overflow-hidden border-l border-white/[0.07] bg-[#0a0812] pt-[env(safe-area-inset-top)] pb-[env(safe-area-inset-bottom)] shadow-[-24px_0_60px_-30px_rgba(0,0,0,0.9)] transition-[transform,opacity] duration-200 ease-out lg:static lg:z-auto lg:w-[330px] lg:shrink-0 lg:translate-x-0 lg:bg-[#0a0812]/60 lg:pt-0 lg:pb-0 lg:opacity-100 lg:shadow-none lg:pointer-events-auto {mobileQueueOpen
					? 'translate-x-0 opacity-100'
					: 'pointer-events-none translate-x-full opacity-0'}"
			>
				<header class="shrink-0 space-y-2.5 border-b border-white/[0.07] px-4 py-3.5">
					<div class="flex items-center justify-between gap-2">
						<div
							class="inline-flex rounded-full border border-white/[0.07] bg-black/25 p-1"
							role="tablist"
							aria-label="Queue and history"
						>
							<button
								type="button"
								role="tab"
								id="right-tab-queue"
								aria-selected={rightTab === 'queue'}
								aria-controls="right-panel-queue"
								class="inline-flex h-8 items-center gap-1.5 rounded-full px-3 text-xs font-semibold transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none {rightTab ===
								'queue'
									? 'bg-accent-gradient text-white shadow-[0_8px_20px_-10px_rgba(217,70,239,0.8)]'
									: 'text-white/55 hover:bg-white/[0.06] hover:text-white'}"
								onclick={() => (rightTab = 'queue')}
							>
								Up next
								<span class="font-mono text-[10px] tabular-nums opacity-75">
									{pendingProposals.length}
								</span>
							</button>
							<button
								type="button"
								role="tab"
								id="right-tab-history"
								aria-selected={rightTab === 'history'}
								aria-controls="right-panel-history"
								class="inline-flex h-8 items-center gap-1.5 rounded-full px-3 text-xs font-semibold transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none {rightTab ===
								'history'
									? 'bg-accent-gradient text-white shadow-[0_8px_20px_-10px_rgba(217,70,239,0.8)]'
									: 'text-white/55 hover:bg-white/[0.06] hover:text-white'}"
								onclick={() => (rightTab = 'history')}
							>
								History
								<span class="font-mono text-[10px] tabular-nums opacity-75">
									{history.length}
								</span>
							</button>
						</div>
						<div class="flex items-center gap-1.5">
							<span
								class="{ICON_TILE} hidden h-9 w-9 rounded-xl sm:inline-flex {rightTab === 'queue'
									? 'text-sky-200'
									: 'text-violet-200'}"
							>
								{#if rightTab === 'queue'}
									<ListMusic class="h-4 w-4" />
								{:else}
									<HistoryIcon class="h-4 w-4" />
								{/if}
							</span>
							<button
								bind:this={mobileQueueCloseEl}
								type="button"
								class="flex h-9 w-9 items-center justify-center rounded-full border border-white/10 bg-white/[0.05] text-white/70 transition hover:bg-white/[0.1] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none lg:hidden"
								onclick={() => (mobileQueueOpen = false)}
								aria-label="Close queue and history"
								title="Close"
							>
								<X class="h-4 w-4" />
							</button>
						</div>
					</div>
					{#if rightTab === 'queue'}
						<div class="flex flex-wrap items-center gap-2">
							{#if queueDurationLabel}
								<span
									class="inline-flex h-6 items-center rounded-full border border-white/[0.08] bg-white/[0.04] px-2 text-[10.5px] font-semibold text-white/55 tabular-nums"
									title="Estimated total duration of queued tracks"
								>
									{queueDurationLabel}
								</span>
							{/if}
							<p
								class="cursor-help text-[11.5px] leading-relaxed text-white/45"
								title={fairnessTooltip}
							>
								Fair queue · {fairQueueHint}
							</p>
						</div>
					{:else}
						<p class="text-[11.5px] leading-relaxed text-white/45">
							Recent plays, newest first. Replays reuse the cached audio when available.
						</p>
					{/if}
				</header>

				{#if rightTab === 'queue'}
					<div
						id="right-panel-queue"
						role="tabpanel"
						aria-labelledby="right-tab-queue"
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
								<p class="mt-3 text-sm font-semibold text-white/80">The queue is empty</p>
								<p class="mt-1 max-w-[240px] text-xs leading-relaxed text-white/45">
									Guests can propose from their phone, or search a track yourself. It starts
									automatically once it's first in line.
								</p>
								<button
									type="button"
									class={buttonClass('secondary', 'sm', 'mt-4')}
									onclick={focusSearch}
								>
									<Search class="h-3.5 w-3.5" />
									Search a track
								</button>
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
											class="rise-in flex items-center gap-2.5 rounded-2xl border px-2.5 py-2.5 transition duration-150 {groupIndex ===
												0 && itemIndex === 0
												? 'border-fuchsia-300/20 bg-fuchsia-500/[0.06]'
												: 'border-transparent bg-white/[0.03] hover:border-white/[0.07] hover:bg-white/[0.05]'}"
										>
											<span
												class="w-5 shrink-0 text-center font-mono text-[11px] font-bold text-white/35 tabular-nums"
											>
												{String(itemIndex + 1).padStart(2, '0')}
											</span>
											<TrackThumb
												baseUrl={localBaseUrl}
												provider={proposal.provider ?? null}
												sourceId={proposal.source_id ?? null}
												label={proposal.title}
												class="h-12 w-12 rounded-xl text-sm"
											/>
											<div class="min-w-0 flex-1">
												<p
													class="truncate text-[13px] font-semibold text-white/95"
													title={proposal.title}
												>
													{proposal.title}
												</p>
												<p class="mt-0.5 flex min-w-0 items-center gap-1.5 text-[11.5px] text-white/45">
													<span class="truncate">{proposal.display_name}</span>
												</p>
												<TrackStatusBadges
													insight={insightFor(proposal.provider, proposal.source_id)}
													showMetrics
													compact
													class="mt-1.5"
												/>
												{#if groupIndex === 0 && itemIndex === 0}
													<span
														class="mt-1 inline-flex items-center gap-1 text-[10px] font-bold tracking-[0.12em] text-fuchsia-200 uppercase"
													>
														<span class="h-1 w-1 rounded-full bg-fuchsia-300"></span>
														up next
													</span>
												{/if}
											</div>
											<button
												type="button"
												class="flex h-8 w-8 shrink-0 items-center justify-center rounded-full border border-white/10 bg-black/20 text-white/45 transition hover:border-rose-400/30 hover:bg-rose-500/15 hover:text-rose-100 focus-visible:ring-2 focus-visible:ring-rose-400/70 focus-visible:outline-none disabled:opacity-40"
												onclick={() => void removePendingProposalAction(proposal)}
												disabled={removingProposalId !== null}
												aria-label="Remove {proposal.title} from the queue"
												title="Remove from queue (host moderation)"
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
				{:else}
					<div
						id="right-panel-history"
						role="tabpanel"
						aria-labelledby="right-tab-history"
						class="flex min-h-0 flex-1 flex-col"
					>
						{#if !booted}
							<div class="space-y-2 p-3" aria-busy="true" aria-label="Loading playback history">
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
						{:else if history.length === 0}
							<div
								class="flex min-h-0 flex-1 flex-col items-center justify-center px-6 py-8 text-center"
							>
								<span
									class="flex h-11 w-11 items-center justify-center rounded-2xl border border-white/[0.07] bg-white/[0.04] text-white/35"
								>
									<HistoryIcon class="h-5 w-5" />
								</span>
								<p class="mt-3 text-sm font-semibold text-white/80">No history yet</p>
								<p class="mt-1 max-w-[240px] text-xs leading-relaxed text-white/45">
									Tracks appear here once they start playing and can be re-added to the queue
									with one click.
								</p>
							</div>
						{:else}
							<ol class="min-h-0 flex-1 space-y-2 overflow-y-auto p-3">
								{#each history as entry (entry.playback_id)}
									{const state = $derived(queueState(entry.provider, entry.source_id))}
									{const busy = $derived(
										addingKey === `${entry.provider}:${entry.source_id}`
									)}
									<li
										class="rise-in flex items-center gap-2.5 rounded-2xl border border-transparent bg-white/[0.03] px-2.5 py-2.5 transition duration-150 hover:border-white/[0.07] hover:bg-white/[0.05]"
									>
										<TrackThumb
											baseUrl={localBaseUrl}
											provider={entry.provider}
											sourceId={entry.source_id}
											label={entry.title}
											class="h-12 w-12 rounded-xl text-sm"
										/>
										<div class="min-w-0 flex-1">
											<p
												class="truncate text-[13px] font-semibold text-white/95"
												title={entry.title}
											>
												{entry.title}
											</p>
											<p class="mt-0.5 flex min-w-0 items-center gap-1.5 text-[11.5px] text-white/45">
												<span class="truncate">{entry.display_name ?? 'a guest'}</span>
												<span class="shrink-0 text-white/25">·</span>
												<span class="shrink-0">{providerLabel(entry.provider)}</span>
											</p>
											<span
												class="mt-1 inline-flex h-5 items-center rounded-full border border-white/[0.08] bg-white/[0.04] px-2 text-[10px] font-semibold text-white/55"
											>
												Round {entry.round}
											</span>
										</div>
										<button
											type="button"
											class={buttonClass(
												state === 'idle' || state === 'added' ? 'primary' : 'success',
												'sm',
												'px-2.5'
											)}
											disabled={addingKey != null || state === 'playing' || state === 'queued'}
											onclick={() => replayHistoryEntry(entry)}
											aria-label={state === 'playing' || state === 'queued'
												? `${entry.title} is already ${state}`
												: `Replay ${entry.title}`}
											title={state === 'playing' || state === 'queued'
												? 'Already in the queue'
												: 'Replay from history (uses cached audio when available)'}
										>
											{#if busy}
												<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
											{:else if state === 'playing' || state === 'queued'}
												<Check class="h-3.5 w-3.5" />
											{:else}
												<Plus class="h-3.5 w-3.5" />
											{/if}
											{state === 'playing'
												? 'Playing'
												: state === 'queued'
													? 'Queued'
													: 'Replay'}
										</button>
									</li>
								{/each}
							</ol>
						{/if}
					</div>
				{/if}
			</aside>
		</div>

		<!-- Mobile bottom navigation -->
		<nav
			inert={expandedOpen || mobileQueueOpen}
			class="shrink-0 border-t border-white/[0.07] bg-[#0a0812] px-1.5 py-1.5 lg:hidden"
			aria-label="Workspaces"
		>
			<ul class="grid grid-cols-4 gap-1">
				{#each NAV_ITEMS as item (item.id)}
					{const Icon = $derived(item.icon)}
					<li>
						<button
							type="button"
							class="flex min-h-12 w-full flex-col items-center justify-center gap-0.5 rounded-xl px-1 py-1 text-[10px] font-semibold transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none {workspace ===
							item.id
								? 'bg-white/[0.08] text-white ring-1 ring-white/10'
								: 'text-white/55 hover:bg-white/[0.05] hover:text-white'}"
							aria-current={workspace === item.id ? 'page' : undefined}
							onclick={() => selectWorkspace(item.id)}
						>
							<span
								class="relative flex h-6 w-6 items-center justify-center rounded-lg {workspace ===
								item.id
									? 'bg-accent-gradient text-white shadow-[0_8px_20px_-10px_rgba(217,70,239,0.8)]'
									: 'bg-white/[0.05] text-white/55'}"
							>
								<Icon class="h-3.5 w-3.5" />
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

<!-- Expanded Now Playing modal -->
{#if expandedOpen && current}
	<div class="fixed inset-0 z-[60] flex items-center justify-center p-2 sm:p-4">
		<button
			type="button"
			class="absolute inset-0 cursor-default bg-black/75"
			onclick={closeExpandedNowPlaying}
			aria-label="Close now playing"
		></button>
		<div
			bind:this={expandedDialogEl}
			role="dialog"
			aria-modal="true"
			aria-labelledby="expanded-now-title"
			class="relative max-h-[calc(100dvh-1rem)] w-full max-w-4xl overflow-y-auto rounded-2xl border border-white/12 bg-[#0c0916] shadow-[0_45px_100px_-35px_rgba(0,0,0,0.98)] sm:max-h-[92vh] sm:rounded-[30px]"
		>
			<NowPlayingBackdrop
				baseUrl={localBaseUrl}
				provider={current.provider}
				sourceId={current.source_id}
				label={current.title}
			/>
			<div class="relative z-10 p-4 sm:p-7">
				<div class="flex items-start justify-between gap-3">
					<div class="flex flex-wrap items-center gap-2">
						<span
							class="inline-flex h-7 items-center gap-1.5 rounded-full border border-fuchsia-300/20 bg-fuchsia-500/10 px-2.5 text-[11px] font-bold tracking-[0.14em] text-fuchsia-100 uppercase"
						>
							<Radio class="h-3.5 w-3.5" />
							Now playing
						</span>
						<span
							class="inline-flex h-7 items-center rounded-full border border-white/[0.08] bg-white/[0.04] px-2.5 text-[11px] font-semibold text-white/60"
						>
							Round {current.round}
						</span>
						<span
							class="inline-flex h-7 items-center rounded-full border border-white/[0.08] bg-white/[0.04] px-2.5 text-[11px] font-semibold text-white/60"
						>
							{providerLabel(current.provider)}
						</span>
					</div>
					<button
						bind:this={expandedCloseEl}
						type="button"
						class="flex h-10 w-10 shrink-0 items-center justify-center rounded-full border border-white/10 bg-white/[0.06] text-white/75 transition hover:bg-white/[0.12] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
						onclick={closeExpandedNowPlaying}
						aria-label="Close now playing"
						title="Close (Escape)"
					>
						<X class="h-4 w-4" />
					</button>
				</div>

				<div class="mt-5 flex flex-col gap-6 sm:flex-row sm:items-start">
					<TrackThumb
						baseUrl={localBaseUrl}
						provider={current.provider}
						sourceId={current.source_id}
						label={current.title}
						eager
						class="aspect-square w-48 shrink-0 self-center rounded-[28px] text-6xl shadow-[0_30px_60px_-25px_rgba(0,0,0,0.85)] ring-1 ring-white/15 sm:w-64 sm:self-start lg:w-72 xl:w-80"
					/>

					<div class="min-w-0 flex-1">
						<h2
							id="expanded-now-title"
							class="line-clamp-3 text-2xl leading-[1.05] font-extrabold tracking-[-0.03em] text-balance text-white [overflow-wrap:anywhere] sm:text-3xl lg:text-4xl"
							title={current.title}
						>
							{current.title}
						</h2>
						<div class="mt-3 flex flex-wrap items-center gap-x-2.5 gap-y-1.5 text-sm text-white/55">
							<Avatar name={current.display_name ?? current.participant ?? 'Guest'} size="sm" />
							<span>
								Proposed by
								<span class="font-semibold text-white/90">
									{current.display_name ?? 'a guest'}
								</span>
							</span>
						</div>
						<TrackStatusBadges
							insight={currentInsight}
							showMetrics
							showTransition
							class="mt-3"
						/>
						{#if currentInsight?.transition?.reasons?.[0]}
							<p class="mt-2 text-xs leading-relaxed text-white/45">
								{currentInsight.transition.reasons.join(' · ')}
							</p>
						{/if}

						<div class="mt-5">
							{@render nowWaveform('lg')}
							<div class="mt-2 flex items-center justify-between gap-3">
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
								<p class="mt-1.5 text-[11px] text-white/40">{seekDisabledReason}</p>
							{:else if waveformUnavailable}
								<p class="mt-1.5 text-[11px] text-white/40">
									Waveform unavailable — using a linear seek bar.
								</p>
							{/if}
						</div>

						<div class="mt-5 flex flex-wrap items-center gap-2.5">
							{#if audioState === 'playing' || audioState === 'paused'}
								<button
									type="button"
									class="bg-accent-gradient flex h-12 w-12 shrink-0 items-center justify-center rounded-full text-white shadow-[0_16px_40px_-12px_rgba(217,70,239,0.8)] transition duration-150 hover:brightness-110 focus-visible:ring-2 focus-visible:ring-fuchsia-300 focus-visible:outline-none active:scale-95 disabled:opacity-50"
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
									class="flex h-12 w-12 shrink-0 items-center justify-center rounded-full border border-white/10 bg-white/[0.05] text-fuchsia-200"
									title="Audio starts automatically — nothing to press"
								>
									<LoaderCircle class="h-5 w-5 animate-spin" />
								</span>
							{:else}
								<span
									class="flex h-12 w-12 shrink-0 items-center justify-center rounded-full border border-white/10 bg-white/[0.04] text-white/25"
									title="Audio starts automatically — nothing to press"
								>
									<Play class="h-5 w-5 translate-x-[1px] fill-current" />
								</span>
							{/if}

							<button
								type="button"
								class={buttonClass('primary', 'lg')}
								onclick={() => void skipAction()}
								disabled={skipBusy}
								title="Host override — fade out and move on to the next track (S)"
							>
								{#if skipBusy}
									<LoaderCircle class="h-4 w-4 animate-spin" />
								{:else}
									<SkipForward class="h-4 w-4" />
								{/if}
								Skip track
							</button>

						</div>

						<div class="mt-4 rounded-2xl border border-white/[0.06] bg-white/[0.03] p-3.5">
							{@render volumeControl('Playback volume', true)}
						</div>
					</div>
				</div>
			</div>
		</div>
	</div>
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

{#if confirmRuntimeAction}
	<ConfirmDialog
		title={confirmRuntimeAction === 'stop' ? 'Stop the party?' : 'Restart the party?'}
		message={confirmRuntimeAction === 'stop'
			? 'Guests will be disconnected and the invite links will stop working until you start the party again.'
			: 'The guest server, invite links and OpenTunnel route will briefly go offline while the party restarts.'}
		confirmLabel={confirmRuntimeAction === 'stop' ? 'Stop party' : 'Restart party'}
		busy={runtimeBusy !== null}
		onconfirm={() => void confirmRuntimeActionNow()}
		oncancel={() => {
			if (!runtimeBusy) confirmRuntimeAction = null;
		}}
	/>
{/if}
