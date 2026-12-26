<script lang="ts">
	import { onMount, tick } from 'svelte';
	import {
		Activity,
		Check,
		Copy,
		Disc3,
		Globe,
		ListMusic,
		LoaderCircle,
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
		Send,
		Settings,
		Share2,
		ShieldCheck,
		SkipForward,
		Sparkles,
		Square,
		TriangleExclamationPoint,
		UserMinus,
		Users,
		Vote,
		Volume2,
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
		getSnapshot,
		hostAddTrack,
		hostVoteSkip,
		kickParticipant,
		makeQrSvg,
		openKioskWindow,
		openSkipVote,
		pausePlayback,
		pingParticipant,
		publicInviteUrl,
		rejectJoin,
		resumePlayback,
		searchMusicPage,
		searchMusicSuggestions,
		seekPlayback,
		setJoinPolicy,
		setPlaybackVolume,
		skipCurrent,
		startParty,
		stopParty,
		subscribePartyEvents,
		type AppInfo,
		type GuestPresence,
		type JoinPolicy,
		type MemberView,
		type MusicSearchResult,
		type PartySnapshot,
		type PlaybackStatus,
		type RuntimeStatus,
		type Waveform as WaveformData
	} from '../lib/api';
	import { EYEBROW, ICON_TILE, buttonClass, clamp01 } from '../lib/ui';
	import { toasts } from '../lib/toast.svelte';
	import Avatar from '../lib/components/Avatar.svelte';
	import ConfirmDialog from '../lib/components/ConfirmDialog.svelte';
	import Toasts from '../lib/components/Toasts.svelte';
	import TrackThumb from '../lib/components/TrackThumb.svelte';
	import VolumeControl from '../lib/components/VolumeControl.svelte';
	import Waveform from '../lib/components/Waveform.svelte';

	type AudioState = 'playing' | 'paused' | 'loading' | 'idle';
	type Workspace = 'play' | 'search' | 'share' | 'salon' | 'settings';
	type ProviderFilter = 'all' | 'youtube' | 'soundcloud';
	type RuntimeAction = 'start' | 'stop' | 'restart';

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
		{ id: 'play', label: 'Play', icon: Play },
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
	let booted = $state(false);
	let booting = $state(true);
	let bootError = $state<string | null>(null);

	let workspace = $state<Workspace>('play');
	let audioBusy = $state(false);
	let skipBusy = $state(false);
	let actionBusy = $state(false);
	let runtimeBusy = $state<RuntimeAction | null>(null);
	let hostVoteBusy = $state<'yes' | 'no' | null>(null);
	let skipVoteBusy = $state(false);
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
	let addingKey = $state<string | null>(null);
	let addedKeys = $state<Set<string>>(new Set());
	let suggestTimer: ReturnType<typeof setTimeout> | undefined;
	let suggestSeq = 0;
	let searchSeq = 0;
	let searchInputEl = $state<HTMLInputElement | null>(null);
	let searchWrapEl = $state<HTMLDivElement | null>(null);
	let mainEl = $state<HTMLElement | null>(null);

	// Room presence + moderation
	let presence = $state<GuestPresence[]>([]);
	let presenceAvailable = $state(true);
	let pingBusy = $state<string | null>(null);
	let confirmKick = $state<MemberView | null>(null);
	let kickBusy = $state(false);

	// TV screen QR codes (generated via makeQrSvg)
	let lanScreenQr = $state<QrState | null>(null);
	let publicScreenQr = $state<QrState | null>(null);
	let lanQrRequestedUrl: string | null = null;
	let publicQrRequestedUrl: string | null = null;

	// Volume, playback anchors, misc
	let volume = $state(1);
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
	const skip = $derived(snapshot?.skip ?? null);
	const skipState = $derived(
		current && skip && skip.playback_id === current.playback_id ? skip : null
	);
	const members = $derived(snapshot?.members ?? []);
	const pendingJoins = $derived(snapshot?.pending_joins ?? []);
	const pendingProposals = $derived(snapshot?.pending_proposals ?? []);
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
	const durationSecs = $derived(
		typeof playback?.duration_secs === 'number' && playback.duration_secs > 0
			? playback.duration_secs
			: null
	);
	const displayPosition = $derived.by<number | null>(() => {
		if (scrubValue != null) return scrubValue;
		return elapsed;
	});
	const progressPct = $derived(
		displayPosition != null && durationSecs
			? Math.min(100, Math.max(0, (displayPosition / durationSecs) * 100))
			: 0
	);
	const waveformPeaks = $derived(
		waveform?.ready && waveform.playback_id === current?.playback_id ? waveform.peaks : []
	);
	const canOpenSkipVote = $derived(Boolean(current) && !skipState?.open);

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

	const yesPct = $derived(
		skipState && skipState.eligible_voters > 0
			? Math.min(100, Math.round((skipState.yes_votes / skipState.eligible_voters) * 100))
			: 0
	);

	const skipStatus = $derived.by(() => {
		if (!skipState) return null;
		if (skipState.open) return { label: 'Skip vote open', tone: 'open' as const };
		if (skipState.outcome === 'passed')
			return { label: 'Skip vote passed', tone: 'passed' as const };
		if (skipState.outcome === 'rejected') {
			return { label: 'Skip vote rejected', tone: 'rejected' as const };
		}
		return { label: 'Skip vote expired', tone: 'expired' as const };
	});

	const skipStatusClass = $derived(
		skipStatus?.tone === 'passed'
			? 'border-emerald-400/25 bg-emerald-500/10 text-emerald-100'
			: skipStatus?.tone === 'rejected'
				? 'border-rose-400/25 bg-rose-500/10 text-rose-100'
				: skipStatus?.tone === 'expired'
					? 'border-amber-300/20 bg-amber-400/[0.08] text-amber-100'
					: 'border-violet-300/25 bg-violet-500/10 text-violet-100'
	);

	const fairQueueHint = $derived.by(() => {
		const round = snapshot?.current_round?.number ?? null;
		if (round != null) return `Round ${round} · fewest played go first`;
		return 'Fewest played tracks go first';
	});

	const filteredResults = $derived(
		providerFilter === 'all' ? results : results.filter((item) => item.provider === providerFilter)
	);

	const selectedProviderLabel = $derived(
		PROVIDERS.find((provider) => provider.value === providerFilter)?.label ?? 'All'
	);

	const auditEntries = $derived([...(snapshot?.audit ?? [])].reverse().slice(0, 60));

	const presenceRows = $derived.by<PresenceRow[]>(() => {
		const byId = new Map(presence.map((entry) => [entry.participant, entry]));
		const rows: PresenceRow[] = members.map((member) => {
			const isHost = Boolean(member.is_host);
			const entry = presenceAvailable ? byId.get(member.participant) : undefined;
			const online = isHost ? true : Boolean(entry?.online);
			const lastSeen = entry?.last_seen_secs ?? null;
			return {
				member,
				isHost,
				online,
				lastSeen,
				statusLabel: presenceLabel(online, lastSeen)
			};
		});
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
				label: 'Public screen · OpenTunnel',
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

	// -----------------------------------------------------------------------
	// Lifecycle
	// -----------------------------------------------------------------------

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
		void connect();
		const pollTimer = setInterval(() => void pollPlayback(), 3000);
		const presenceTimer = setInterval(() => void pollPresence(), 3000);
		void pollPresence();
		const tickTimer = setInterval(() => {
			if (anchorRunning) clockNow = Date.now();
		}, 250);
		return () => {
			disposed = true;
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
			if (waveform?.ready && waveform.playback_id === id) {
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

	async function refreshWaveform(playbackId: string) {
		try {
			const next = await getCurrentWaveform();
			if (disposed || next.playback_id !== playbackId || current?.playback_id !== playbackId) {
				return;
			}
			waveform = next;
			if (next.ready && waveformTimer) {
				clearInterval(waveformTimer);
				waveformTimer = undefined;
			}
		} catch {
			// Waveform is optional.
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
					onNotice: (notice) => {
						if (disposed) return;
						if (notice.level === 'error') toasts.push('error', notice.message);
						else toasts.push('info', notice.message);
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
			const [snap, audio, rt] = await Promise.all([
				getSnapshot(),
				getPlaybackStatus(),
				getRuntimeStatus()
			]);
			if (disposed) return;
			snapshot = snap;
			applyPlayback(audio);
			runtime = rt;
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

	async function openSkipVoteAction() {
		if (skipVoteBusy || !current) return;
		skipVoteBusy = true;
		try {
			snapshot = await openSkipVote();
			toasts.info('Skip vote opened', 'Guests can now vote to skip this track.');
		} catch (err) {
			toasts.error("Couldn't open the skip vote", err);
		} finally {
			skipVoteBusy = false;
		}
	}

	async function hostVote(choice: 'yes' | 'no') {
		if (hostVoteBusy) return;
		hostVoteBusy = choice;
		try {
			snapshot = await hostVoteSkip(choice);
			toasts.success(choice === 'yes' ? 'Voted to skip' : 'Voted to keep');
		} catch (err) {
			toasts.error("Couldn't record your vote", err);
		} finally {
			hostVoteBusy = null;
		}
	}

	async function seekTo(position: number) {
		if (!current || seekBusy || audioState === 'loading') return;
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

	async function pingGuest(participant: string, name: string, online: boolean) {
		if (pingBusy) return;
		if (!online) {
			toasts.info('Ping unavailable', `${name} is offline right now.`);
			return;
		}
		pingBusy = participant;
		try {
			const sent = await pingParticipant(participant);
			if (disposed) return;
			if (sent) toasts.success('Ping sent', `Nudged ${name}.`);
			else toasts.warning('Ping unavailable', `${name} could not be reached.`);
		} catch (err) {
			toasts.error("Couldn't ping that guest", err);
		} finally {
			pingBusy = null;
		}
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
		if (workspace === next) return;
		if (confirmKick && !kickBusy) confirmKick = null;
		workspace = next;
		void tick().then(() => mainEl?.scrollTo({ top: 0 }));
	}

	function focusSearch() {
		void tick().then(() => {
			searchInputEl?.focus();
			searchInputEl?.select();
			if (suggestions.length > 0) suggestionsOpen = true;
		});
	}

	function handleGlobalKeydown(event: KeyboardEvent) {
		if (confirmKick) {
			if (event.key === 'Escape' && !kickBusy) {
				event.preventDefault();
				confirmKick = null;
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
		if (event.key === '/' && !event.ctrlKey && !event.metaKey && !event.altKey) {
			const target = event.target as HTMLElement | null;
			const tag = target?.tagName?.toLowerCase();
			const editable =
				tag === 'input' ||
				tag === 'textarea' ||
				tag === 'select' ||
				Boolean(target?.isContentEditable);
			if (!editable) {
				event.preventDefault();
				focusSearch();
			}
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

	function chooseSuggestion(value: string) {
		query = value;
		closeSuggestions();
		submitSearch();
	}

	function submitSearch() {
		const trimmed = query.trim();
		if (!trimmed) {
			focusSearch();
			return;
		}
		closeSuggestions();
		selectWorkspace('search');
		void runSearch(trimmed);
	}

	async function runSearch(raw: string) {
		const trimmed = raw.trim();
		if (!trimmed) return;
		const seq = ++searchSeq;
		submittedQuery = trimmed;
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

	async function addTrack(item: MusicSearchResult) {
		const key = `${item.provider}:${item.source_id}`;
		if (addingKey) return;
		addingKey = key;
		try {
			const next = await hostAddTrack(item.provider, item.source_id, item.title);
			snapshot = next;
			addedKeys = new Set([...addedKeys, key]);
			toasts.success('Added to the queue', item.title);
		} catch (err) {
			toasts.error("Couldn't add that track", err);
		} finally {
			addingKey = null;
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
	<title>{snapshot?.party_name ? `${snapshot.party_name} · Party Player` : 'Party Player'}</title>
	<meta
		name="description"
		content="Party Player host console — invite guests, search music, manage the room and keep the music flowing."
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

<div class="h-screen w-full overflow-x-auto overflow-y-hidden">
	<div class="flex h-full min-w-[1040px] flex-col">
		<!-- Top persistent bar -->
		<header
			class="relative z-30 flex h-16 shrink-0 items-center gap-3 border-b border-white/[0.07] bg-[#0a0812] px-4"
		>
			<div class="flex w-[212px] shrink-0 items-center gap-3">
				<div class="brand-mark">
					<Disc3 class="h-[21px] w-[21px]" strokeWidth={2.2} />
				</div>
				<div class="min-w-0 leading-tight">
					<p class="text-[10px] font-bold tracking-[0.2em] text-white/40 uppercase">Party Player</p>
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

			<!-- Unique always-visible search input -->
			<div class="flex min-w-0 flex-1 justify-center px-2">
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
							aria-expanded={suggestionsOpen && suggestions.length > 0}
							aria-activedescendant={suggestionsOpen && activeSuggestion >= 0
								? `master-search-suggestion-${activeSuggestion}`
								: undefined}
							class="h-10 w-full rounded-2xl border border-white/10 bg-white/[0.05] pl-9 text-sm text-white placeholder:text-white/35 focus:border-fuchsia-300/50 focus:ring-2 focus:ring-fuchsia-400/20 focus:outline-none {query
								? 'pr-10'
								: 'pr-24'}"
							oninput={handleQueryInput}
							onkeydown={onSearchKeydown}
							onfocus={() => {
								if (suggestions.length > 0) suggestionsOpen = true;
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
								title="Focus search"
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
					{/if}
				</div>
			</div>

			<!-- Compact status pills -->
			<div class="flex shrink-0 items-center gap-2">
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
							class="inline-flex h-8 items-center gap-2 rounded-full border border-sky-400/25 bg-sky-500/10 px-3 text-xs font-semibold text-sky-100"
							title="Reachable from the Internet — OpenTunnel active"
						>
							<Globe class="h-3.5 w-3.5" />
							Internet
						</span>
					{:else}
						<span
							class="inline-flex h-8 items-center gap-2 rounded-full border border-white/[0.08] bg-white/[0.04] px-3 text-xs font-semibold text-white/55"
							title="Guests on this Wi-Fi can join"
						>
							<Wifi class="h-3.5 w-3.5" />
							Local
						</span>
					{/if}
				{:else if !booted}
					<span class="skeleton h-8 w-16 rounded-full"></span>
					<span class="skeleton h-8 w-24 rounded-full"></span>
				{:else}
					<span
						class="inline-flex h-8 items-center gap-2 rounded-full border border-white/[0.08] bg-white/[0.04] px-3 text-xs font-semibold text-white/55"
					>
						<span class="h-1.5 w-1.5 rounded-full bg-white/30"></span>
						Offline
					</span>
					<span
						class="inline-flex h-8 items-center gap-2 rounded-full border border-white/[0.08] bg-white/[0.04] px-3 text-xs font-semibold text-white/55"
					>
						<Wifi class="h-3.5 w-3.5" />
						Local
					</span>
				{/if}
			</div>
		</header>

		<div class="flex min-h-0 flex-1">
			<!-- Left sidebar -->
			<aside class="flex w-[228px] shrink-0 flex-col border-r border-white/[0.07] bg-[#0a0812]/60">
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

				<!-- Compact persistent mini-player (hidden on Play, no duplicate volume slider) -->
				{#if booted && snapshot && workspace !== 'play'}
					<div class="shrink-0 border-t border-white/[0.07] p-3">
						<div class="rounded-2xl border border-white/[0.07] bg-white/[0.035] p-3">
							{#if current}
								<div class="flex items-center gap-2.5">
									<TrackThumb
										baseUrl={localBaseUrl}
										provider={current.provider}
										sourceId={current.source_id}
										label={current.title}
										class="h-11 w-11 rounded-xl text-xs"
									/>
									<div class="min-w-0 flex-1">
										<p
											class="truncate text-[12.5px] font-semibold text-white/95"
											title={current.title}
										>
											{current.title}
										</p>
										<p class="mt-0.5 truncate text-[11px] text-white/45">
											{current.display_name ?? 'Guest'}
										</p>
									</div>
								</div>
								<div class="mt-2.5">
									<Waveform
										peaks={waveformPeaks}
										progress={progressPct}
										size="sm"
										label="Playback progress"
									/>
									<div
										class="mt-1 flex items-center justify-between font-mono text-[10px] text-white/40 tabular-nums"
									>
										<span>{formatDuration(elapsed ?? 0)}</span>
										<span>{formatDuration(durationSecs)}</span>
									</div>
								</div>
								<div class="mt-2.5 flex items-center gap-1.5">
									<button
										type="button"
										class="bg-accent-gradient flex h-9 w-9 shrink-0 items-center justify-center rounded-full text-white shadow-[0_10px_24px_-12px_rgba(217,70,239,0.8)] transition duration-150 hover:brightness-110 focus-visible:ring-2 focus-visible:ring-fuchsia-300 focus-visible:outline-none active:scale-95 disabled:pointer-events-none disabled:opacity-40"
										onclick={() => void togglePlayback()}
										disabled={audioBusy || (audioState !== 'playing' && audioState !== 'paused')}
										aria-label={audioState === 'paused'
											? 'Resume playback'
											: audioState === 'playing'
												? 'Pause playback'
												: 'Playback unavailable'}
										title={audioState === 'paused'
											? 'Resume'
											: audioState === 'playing'
												? 'Pause'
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
										class={buttonClass('secondary', 'sm', 'min-w-0 flex-1 px-2.5')}
										onclick={() => void skipAction()}
										disabled={skipBusy}
										title="Skip this track"
									>
										{#if skipBusy}
											<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
										{:else}
											<SkipForward class="h-3.5 w-3.5" />
										{/if}
										Skip
									</button>
								</div>
							{:else}
								<div class="flex items-center gap-2.5 text-white/45">
									<span
										class="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border border-white/[0.07] bg-white/[0.04]"
									>
										<ListMusic class="h-4 w-4" />
									</span>
									<div class="min-w-0">
										<p class="text-xs font-semibold text-white/75">Nothing playing</p>
										<p class="truncate text-[11px] text-white/40">Tracks start automatically.</p>
									</div>
								</div>
							{/if}
						</div>
					</div>
				{/if}
			</aside>

			<!-- Main workspace: the only scrolling content region -->
			<main
				bind:this={mainEl}
				class="min-h-0 min-w-0 flex-1 overflow-y-auto"
				onscroll={handleMainScroll}
			>
				{#if !booted}
					<div class="space-y-5 p-5 lg:p-7" aria-busy="true" aria-label="Loading party">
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
				{:else if workspace === 'play'}
					<!-- ============================ LIRE ============================ -->
					<div class="mx-auto w-full max-w-[1120px] p-5 lg:p-7">
						<section
							aria-label="Now playing"
							class="panel isolate overflow-hidden rounded-[28px] p-5 sm:p-7"
						>
							<div
								class="pointer-events-none absolute -top-44 -right-28 -z-10 h-[420px] w-[420px] rounded-full"
								style="background: radial-gradient(circle, rgba(217,70,239,0.15), transparent 68%)"
							></div>
							<div
								class="pointer-events-none absolute -bottom-52 -left-24 -z-10 h-[380px] w-[380px] rounded-full"
								style="background: radial-gradient(circle, rgba(124,58,237,0.16), transparent 68%)"
							></div>

							{#if current}
								<div class="flex flex-wrap items-start justify-center gap-6 lg:gap-8">
									<!-- Large artwork -->
									<TrackThumb
										baseUrl={localBaseUrl}
										provider={current.provider}
										sourceId={current.source_id}
										label={current.title || current.display_name || current.participant}
										eager
										class="aspect-square w-56 rounded-3xl text-6xl shadow-[0_30px_60px_-25px_rgba(0,0,0,0.85)] ring-1 ring-white/15 sm:w-64 lg:w-72 xl:w-80"
									/>

									<div class="min-w-[300px] flex-1 basis-[320px]">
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

										<h2
											class="mt-3 line-clamp-3 text-3xl leading-[1.05] font-extrabold tracking-[-0.03em] text-balance [overflow-wrap:anywhere] text-white lg:text-4xl"
											title={current.title}
										>
											{current.title}
										</h2>
										<div
											class="mt-3 flex flex-wrap items-center gap-x-2.5 gap-y-1.5 text-sm text-white/55"
										>
											<Avatar
												name={current.display_name ?? current.participant ?? 'Guest'}
												size="sm"
											/>
											<span>
												Proposed by
												<span class="font-semibold text-white/90">
													{current.display_name ?? 'a guest'}
												</span>
											</span>
										</div>

										<!-- Single large interactive waveform -->
										<div class="mt-6">
											<Waveform
												peaks={waveformPeaks}
												progress={progressPct}
												interactive={durationSecs != null}
												disabled={!durationSecs || seekBusy || audioState === 'loading'}
												size="lg"
												label="Seek in current track"
												onseek={(ratio) => {
													if (durationSecs) void seekTo(ratio * durationSecs);
												}}
											/>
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

											{#if audioState === 'loading'}
												<div
													class="mt-3 flex items-center gap-3 rounded-2xl border border-white/[0.07] bg-white/[0.03] px-3.5 py-2.5"
												>
													<LoaderCircle class="h-4 w-4 shrink-0 animate-spin text-fuchsia-200" />
													<span class="min-w-0 truncate text-xs font-semibold text-white/75">
														{preparingLabel}
													</span>
													<div
														class="relative h-1.5 min-w-[80px] flex-1 overflow-hidden rounded-full bg-white/[0.08]"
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

										<!-- Controls -->
										<div class="mt-6 flex flex-wrap items-center gap-x-3 gap-y-4">
											{#if audioState === 'playing' || audioState === 'paused'}
												<button
													type="button"
													class="bg-accent-gradient flex h-14 w-14 shrink-0 items-center justify-center rounded-full text-white shadow-[0_16px_40px_-12px_rgba(217,70,239,0.8)] transition duration-150 hover:brightness-110 focus-visible:ring-2 focus-visible:ring-fuchsia-300 focus-visible:ring-offset-2 focus-visible:ring-offset-[#0b0912] focus-visible:outline-none active:scale-95 disabled:opacity-50"
													onclick={() => void togglePlayback()}
													disabled={audioBusy}
													aria-label={audioState === 'paused'
														? 'Resume playback'
														: 'Pause playback'}
													title={audioState === 'paused' ? 'Resume' : 'Pause'}
												>
													{#if audioBusy}
														<LoaderCircle class="h-6 w-6 animate-spin" />
													{:else if audioState === 'paused'}
														<Play class="h-6 w-6 translate-x-[1px] fill-current" />
													{:else}
														<Pause class="h-6 w-6 fill-current" />
													{/if}
												</button>
											{:else if audioState === 'loading'}
												<span
													class="flex h-14 w-14 shrink-0 items-center justify-center rounded-full border border-white/10 bg-white/[0.05] text-fuchsia-200"
													title="Audio starts automatically — nothing to press"
												>
													<LoaderCircle class="h-6 w-6 animate-spin" />
												</span>
											{:else}
												<span
													class="flex h-14 w-14 shrink-0 items-center justify-center rounded-full border border-white/10 bg-white/[0.04] text-white/25"
													title="Audio starts automatically — nothing to press"
												>
													<Play class="h-6 w-6 translate-x-[1px] fill-current" />
												</span>
											{/if}

											<button
												type="button"
												class={buttonClass('primary', 'lg')}
												onclick={() => void skipAction()}
												disabled={skipBusy}
												title="Host override — fade out and move on to the next track"
											>
												{#if skipBusy}
													<LoaderCircle class="h-4 w-4 animate-spin" />
												{:else}
													<SkipForward class="h-4 w-4" />
												{/if}
												Skip track
											</button>

											{#if canOpenSkipVote}
												<button
													type="button"
													class={buttonClass('secondary', 'lg')}
													onclick={() => void openSkipVoteAction()}
													disabled={skipVoteBusy}
													title="Ask guests to vote whether to skip this track"
												>
													{#if skipVoteBusy}
														<LoaderCircle class="h-4 w-4 animate-spin" />
													{:else}
														<Vote class="h-4 w-4" />
													{/if}
													Open skip vote
												</button>
											{/if}

											<div class="ml-auto flex max-w-[300px] min-w-[210px] flex-1 items-center">
												{@render volumeControl('Playback volume', true)}
											</div>
										</div>

										<!-- Host skip vote controls -->
										{#if skipState?.open}
											<div
												class="mt-5 rounded-2xl border border-violet-300/20 bg-violet-500/[0.07] p-4"
											>
												<div class="flex flex-wrap items-center justify-between gap-2">
													<span
														class="inline-flex items-center gap-2 text-[11px] font-bold tracking-[0.14em] text-violet-100 uppercase"
													>
														<Vote class="h-3.5 w-3.5" />
														Skip vote open
													</span>
													<span class="font-mono text-[11px] text-violet-100/80 tabular-nums">
														{skipState.yes_votes}/{skipState.eligible_voters} yes · &gt;50% required
													</span>
												</div>
												<div class="mt-3 h-1.5 w-full overflow-hidden rounded-full bg-white/10">
													<div
														class="h-full rounded-full bg-emerald-400 transition-[width] duration-500"
														style="width: {yesPct}%"
													></div>
												</div>
												<p class="mt-2 text-[11.5px] leading-relaxed text-white/50">
													{skipState.no_votes} keep · {skipState.votes_cast} of
													{skipState.eligible_voters} voted · absence counts as keep.
												</p>
												<div class="mt-3 flex flex-wrap items-center gap-2">
													<button
														type="button"
														class={buttonClass('success', 'md')}
														onclick={() => void hostVote('yes')}
														disabled={hostVoteBusy != null}
													>
														{#if hostVoteBusy === 'yes'}
															<LoaderCircle class="h-4 w-4 animate-spin" />
														{:else}
															<Check class="h-4 w-4" />
														{/if}
														Yes, skip
													</button>
													<button
														type="button"
														class={buttonClass('secondary', 'md')}
														onclick={() => void hostVote('no')}
														disabled={hostVoteBusy != null}
													>
														{#if hostVoteBusy === 'no'}
															<LoaderCircle class="h-4 w-4 animate-spin" />
														{:else}
															<X class="h-4 w-4" />
														{/if}
														Keep track
													</button>
												</div>
											</div>
										{:else if skipStatus}
											<div
												class="mt-5 flex flex-wrap items-center gap-2 rounded-2xl border px-4 py-3 text-xs font-semibold {skipStatusClass}"
											>
												<Vote class="h-3.5 w-3.5" />
												<span>{skipStatus.label}</span>
												<span class="text-white/30">·</span>
												<span class="font-mono text-[11px] font-medium tabular-nums">
													{skipState?.yes_votes ?? 0}/{skipState?.eligible_voters ?? 0} yes · {skipState?.no_votes ??
														0} keep
												</span>
											</div>
										{/if}
									</div>
								</div>
							{:else}
								<!-- Empty states -->
								<div
									class="flex flex-col items-center justify-center px-2 py-12 text-center sm:py-16"
								>
									{#if runtime && !runtime.active}
										<div
											class="flex h-20 w-20 items-center justify-center rounded-[26px] border border-white/10 bg-white/[0.05] text-white/70"
										>
											<Power class="h-8 w-8" />
										</div>
										<p class="{EYEBROW} mt-6">Party stopped</p>
										<h2
											class="mt-2 max-w-xl text-3xl font-extrabold tracking-tight text-balance text-white"
										>
											The party is taking a quick break
										</h2>
										<p class="mt-3 max-w-md text-sm leading-relaxed text-white/55">
											Start the party to open guest access, bring the music back and let everyone
											queue again.
										</p>
										<button
											type="button"
											class={buttonClass('primary', 'lg', 'mt-6')}
											onclick={() => void startPartyAction()}
											disabled={runtimeBusy !== null}
										>
											{#if runtimeBusy === 'start'}
												<LoaderCircle class="h-4 w-4 animate-spin" />
											{:else}
												<Power class="h-4 w-4" />
											{/if}
											Start party
										</button>
									{:else if pendingProposals.length > 0}
										<div
											class="flex h-20 w-20 items-center justify-center rounded-full border border-white/10 bg-white/[0.05]"
										>
											<LoaderCircle class="h-8 w-8 animate-spin text-fuchsia-200" />
										</div>
										<p class="{EYEBROW} mt-6">Smart mix</p>
										<h2
											class="mt-2 max-w-xl text-3xl font-extrabold tracking-tight text-balance text-white"
										>
											Cueing up the next track…
										</h2>
										<p class="mt-3 max-w-md text-sm leading-relaxed text-white/55">
											<span class="font-semibold text-white/85">
												{pendingProposals[0].title}
											</span>
											by {pendingProposals[0].display_name} starts automatically in a moment.
										</p>
									{:else}
										<div
											class="flex h-20 w-20 items-center justify-center rounded-[26px] border border-white/10 bg-white/[0.05] text-white/80"
										>
											<Search class="h-8 w-8" />
										</div>
										<p class="{EYEBROW} mt-6">Waiting for the first track</p>
										<h2
											class="mt-2 max-w-xl text-3xl font-extrabold tracking-tight text-balance text-white"
										>
											Search a track to get the party started
										</h2>
										<p class="mt-3 max-w-md text-sm leading-relaxed text-white/55">
											Use the search bar at the top or invite guests from Share so they can
											propose songs from their phones. Playback starts all by itself.
										</p>
										<button
											type="button"
											class={buttonClass('primary', 'lg', 'mt-6')}
											onclick={focusSearch}
										>
											<Search class="h-4 w-4" />
											Search a track
										</button>
									{/if}
								</div>
							{/if}
						</section>
					</div>
				{:else if workspace === 'search'}
					<!-- ========================== RECHERCHER ========================== -->
					<div class="mx-auto w-full max-w-[940px] p-5 lg:p-7">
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
									class="flex items-center gap-1 rounded-full border border-white/[0.07] bg-black/25 p-1"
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
											class="flex items-center gap-3.5 rounded-2xl border border-white/[0.05] bg-white/[0.025] p-2.5"
										>
											<div class="skeleton h-[68px] w-[68px] shrink-0 rounded-2xl"></div>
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
											{const added = $derived(addedKeys.has(key))}
											{const busy = $derived(addingKey === key)}
											<li
												class="flex items-center gap-3.5 rounded-2xl border border-white/[0.05] bg-white/[0.03] p-2.5 transition hover:border-white/[0.09] hover:bg-white/[0.05]"
											>
												<TrackThumb
													baseUrl={localBaseUrl}
													provider={item.provider}
													sourceId={item.source_id}
													label={item.title}
													class="h-[68px] w-[68px] rounded-2xl text-lg"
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
													class={buttonClass(added ? 'success' : 'primary', 'sm')}
													disabled={addingKey != null}
													onclick={() => void addTrack(item)}
													aria-label={added
														? `${item.title} added to queue — add again`
														: `Add ${item.title} to queue`}
													title="Add to the queue"
												>
													{#if busy}
														<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
													{:else if added}
														<Check class="h-3.5 w-3.5" />
													{:else}
														<Plus class="h-3.5 w-3.5" />
													{/if}
													{added ? 'Added' : 'Add'}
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
					<!-- =========================== PARTAGER =========================== -->
					<div class="mx-auto w-full max-w-[980px] space-y-5 p-5 lg:p-7">
						<header>
							<p class={EYEBROW}>Share</p>
							<h2 class="mt-1 text-2xl font-extrabold tracking-tight text-white">
								Invite &amp; party access
							</h2>
							<p class="mt-1 text-sm text-white/50">
								One place for the guest invite, the party runtime and the TV screen links.
							</p>
						</header>

						<!-- Invite card -->
						<section aria-labelledby="share-invite-title" class="panel rounded-[28px] p-5 lg:p-6">
							<div class="flex items-start justify-between gap-3">
								<div>
									<p class={EYEBROW}>Invite</p>
									<h2
										id="share-invite-title"
										class="mt-1 text-xl font-extrabold tracking-tight text-white"
									>
										Scan to join
									</h2>
								</div>
								{#if guestInfo}
									<span
										class="inline-flex h-7 items-center gap-1.5 rounded-full border border-emerald-400/25 bg-emerald-500/10 px-2.5 text-[11px] font-bold tracking-wider text-emerald-100 uppercase"
									>
										<span class="live-dot h-1.5 w-1.5 rounded-full bg-emerald-400"></span>
										Open
									</span>
								{:else if runtime?.active}
									<span
										class="inline-flex h-7 items-center gap-1.5 rounded-full border border-amber-300/25 bg-amber-400/10 px-2.5 text-[11px] font-bold tracking-wider text-amber-100 uppercase"
									>
										<LoaderCircle class="h-3 w-3 animate-spin" />
										Opening
									</span>
								{/if}
							</div>

							{#if guestInfo}
								<div class="mt-5 flex flex-wrap items-start gap-5">
									<div class="mx-auto w-[200px] shrink-0">
										<div
											class="qr-frame rounded-[24px] bg-white p-3 shadow-[0_24px_50px_-20px_rgba(0,0,0,0.8)] ring-1 ring-white/25"
										>
											{#if displayedQrSvg}
												{@html displayedQrSvg}
											{:else}
												<div
													class="flex aspect-square items-center justify-center rounded-xl bg-white p-3 text-center text-xs font-semibold text-slate-500"
												>
													QR unavailable
												</div>
											{/if}
										</div>
										<p class="mt-2.5 text-center text-xs leading-relaxed text-white/50">
											{#if usingPublicInvite}
												Scan to join from anywhere — public OpenTunnel invite.
											{:else}
												Scan to join on this Wi-Fi — local invite.
											{/if}
										</p>
									</div>

									<div class="min-w-[240px] flex-1 basis-[260px] space-y-3">
										<div
											class="rounded-2xl border py-2.5 pr-3 pl-3.5 {usingPublicInvite
												? 'border-sky-400/25 bg-sky-500/[0.08]'
												: 'border-white/[0.07] bg-black/25'}"
										>
											<p
												class="flex items-center gap-1.5 text-[10px] font-semibold tracking-[0.16em] uppercase {usingPublicInvite
													? 'text-sky-200/80'
													: 'text-white/35'}"
											>
												{#if usingPublicInvite}
													<Globe class="h-3 w-3" />
													OpenTunnel link
												{:else}
													<Wifi class="h-3 w-3" />
													On this Wi-Fi
												{/if}
											</p>
											<p
												class="mt-1 font-mono text-[12px] leading-relaxed break-all text-white/85 select-all"
											>
												{displayedInviteUrl}
											</p>
										</div>

										<div class="space-y-2">
											<button
												type="button"
												class={buttonClass('primary', 'md', 'w-full')}
												onclick={() =>
													void copyText(
														displayedInviteUrl,
														usingPublicInvite ? 'Public invite link' : 'Invite link'
													)}
											>
												<Copy class="h-4 w-4" />
												Copy {usingPublicInvite ? 'public invite link' : 'LAN invite link'}
											</button>
											{#if publicUrl}
												<button
													type="button"
													class={buttonClass('secondary', 'md', 'w-full')}
													onclick={() => (showLanInvite = !showLanInvite)}
												>
													{#if usingPublicInvite}
														<QrCode class="h-4 w-4" />
														Show LAN QR &amp; link
													{:else}
														<Globe class="h-4 w-4" />
														Show public QR &amp; link
													{/if}
												</button>
											{/if}
										</div>

										{#if guestInfo.mdns_host}
											<p class="flex items-center gap-2 px-1 text-xs text-white/45">
												<Wifi class="h-3.5 w-3.5 shrink-0 text-white/35" />
												Also at
												<span class="truncate font-mono text-white/70">
													{guestInfo.mdns_host}
												</span>
											</p>
										{/if}
										{#if guestInfo.mdns_error}
											<p
												class="flex items-start gap-2 px-1 text-xs leading-relaxed text-amber-200/70"
											>
												<TriangleExclamationPoint class="mt-0.5 h-3.5 w-3.5 shrink-0" />
												{guestInfo.mdns_error}
											</p>
										{/if}

										<div class="space-y-2 pt-1">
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
															<p
																class="mt-0.5 font-mono text-[11px] leading-relaxed break-all text-sky-50/70"
															>
																{publicUrl}
															</p>
														{:else}
															<p class="mt-0.5 text-[11px] text-white/45">Assigning public URL…</p>
														{/if}
													{:else if runtime?.tunnel?.error}
														<p class="mt-0.5 text-[11px] leading-relaxed text-amber-100/70">
															{runtime.tunnel.error}
														</p>
													{:else}
														<p class="mt-0.5 text-[11px] leading-relaxed text-white/40">
															{runtime?.active
																? 'No public route yet — guests on this Wi-Fi can still join.'
																: 'Starts with the party.'}
														</p>
													{/if}
												</div>
											</div>
										</div>

										{#if runtime?.error}
											<p
												class="rounded-2xl border border-rose-400/20 bg-rose-500/[0.08] px-3.5 py-2.5 text-xs leading-relaxed text-rose-100/85"
											>
												{runtime.error}
											</p>
										{/if}
									</div>
								</div>
							{:else if runtime?.active}
								<div
									class="mt-5 flex flex-col items-center justify-center gap-4 rounded-2xl border border-dashed border-white/10 px-4 py-10 text-center"
								>
									<div class="relative flex h-32 w-32 items-center justify-center">
										<div class="skeleton absolute inset-0 rounded-[24px] opacity-60"></div>
										<LoaderCircle class="relative h-7 w-7 animate-spin text-fuchsia-200" />
									</div>
									<div>
										<p class="text-sm font-semibold text-white/85">Opening the guest server…</p>
										<p class="mt-1 text-xs leading-relaxed text-white/45">
											The invite QR code and links appear here as soon as they're ready.
										</p>
									</div>
									{#if runtime.error}
										<p
											class="max-w-sm rounded-2xl border border-rose-400/20 bg-rose-500/[0.08] px-3 py-2 text-xs leading-relaxed text-rose-100/85"
										>
											{runtime.error}
										</p>
									{/if}
								</div>
							{:else}
								<div
									class="mt-5 flex flex-col items-center justify-center gap-3 rounded-2xl border border-dashed border-white/10 px-4 py-10 text-center"
								>
									<span
										class="flex h-16 w-16 items-center justify-center rounded-[22px] border border-white/10 bg-white/[0.04] text-white/35"
									>
										<QrCode class="h-7 w-7" />
									</span>
									<div>
										<p class="text-sm font-semibold text-white/80">Invite opens with the party</p>
										<p class="mt-1 max-w-sm text-xs leading-relaxed text-white/45">
											Start the party below and the QR code, invite link and TV screen links appear
											here, ready to share.
										</p>
									</div>
								</div>
							{/if}
						</section>

						<!-- Runtime actions -->
						<section aria-labelledby="share-runtime-title" class="panel rounded-[28px] p-5 lg:p-6">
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
										Starting the party opens the local guest server, mDNS address and the OpenTunnel
										internet route together. Stopping closes guest access.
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
										onclick={() => void restartPartyAction()}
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
										onclick={() => void stopPartyAction()}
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
						</section>

						<!-- TV screen -->
						<section aria-labelledby="share-tv-title" class="panel rounded-[28px] p-5 lg:p-6">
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
								page can also be opened from the guest join screen (“Show TV screen”) or in any browser.
								The LAN link works for devices on this Wi-Fi; the OpenTunnel link works from anywhere
								while the party is live.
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
											class="flex items-center gap-4 rounded-2xl border border-white/[0.07] bg-white/[0.03] p-3.5"
										>
											<div class="qr-frame w-24 shrink-0 rounded-2xl bg-white p-2 xl:w-28">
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
																link.key === 'public' ? 'Public TV link' : 'LAN TV link'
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
					<!-- ============================ SALON ============================ -->
					<div class="mx-auto w-full max-w-[940px] space-y-5 p-5 lg:p-7">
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
						<section aria-labelledby="salon-policy-title" class="panel rounded-[28px] p-5 lg:p-6">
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
								class="mt-4 grid grid-cols-3 gap-1 rounded-2xl border border-white/[0.07] bg-black/25 p-1"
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
						<section aria-labelledby="salon-members-title" class="panel rounded-[28px] p-5 lg:p-6">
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
									<p class="mt-0.5 text-xs text-white/45">Presence refreshes every few seconds.</p>
								</div>
							</div>

							{#if presenceRows.length === 0}
								<div
									class="mt-4 rounded-2xl border border-dashed border-white/10 px-4 py-6 text-center"
								>
									<p class="text-sm font-semibold text-white/80">No one in the room yet</p>
									<p class="mt-1 text-xs leading-relaxed text-white/45">
										Share the invite from Share and guests will appear here the moment they join.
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
											<div class="flex shrink-0 items-center gap-1.5">
												<button
													type="button"
													class={buttonClass('secondary', 'sm', 'px-3')}
													onclick={() =>
														void pingGuest(
															row.member.participant,
															row.member.display_name,
															row.online
														)}
													disabled={pingBusy === row.member.participant}
													title={row.online ? 'Ping this guest' : 'Guest is offline'}
													aria-label="Ping {row.member.display_name}"
												>
													{#if pingBusy === row.member.participant}
														<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
													{:else}
														<Send class="h-3.5 w-3.5" />
													{/if}
													Ping
												</button>
												{#if !row.isHost}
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
												{/if}
											</div>
										</li>
									{/each}
								</ul>
							{/if}

							<p
								class="mt-4 rounded-2xl border border-white/[0.06] bg-white/[0.02] px-3.5 py-3 text-xs leading-relaxed text-white/45"
							>
								<span class="font-semibold text-white/70">Fair queue:</span> the queue re-ranks by completed
								tracks — guests with fewer played tracks go first and newcomers jump ahead. Only completed
								tracks count.
							</p>
						</section>
					</div>
				{:else}
					<!-- =========================== SETTINGS =========================== -->
					<div class="mx-auto w-full max-w-[900px] space-y-5 p-5 lg:p-7">
						<header>
							<p class={EYEBROW}>Settings</p>
							<h2 class="mt-1 text-2xl font-extrabold tracking-tight text-white">Settings</h2>
							<p class="mt-1 text-sm text-white/50">Playback, audio health and recent activity.</p>
						</header>

						<!-- Playback volume + Auto-DJ -->
						<section
							aria-labelledby="settings-playback-title"
							class="panel rounded-[28px] p-5 lg:p-6"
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
										Output level for playback — also available in the Play player controls.
									</p>
								</div>
							</div>
							<div class="mt-4 rounded-2xl border border-white/[0.06] bg-white/[0.03] p-3.5">
								{@render volumeControl('Master volume', true)}
							</div>

							<div
								class="mt-3 flex items-start gap-3 rounded-2xl border border-white/[0.06] bg-white/[0.02] p-4"
							>
								<span
									class="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border border-fuchsia-400/20 bg-fuchsia-500/10 text-fuchsia-200"
								>
									<Sparkles class="h-4 w-4" />
								</span>
								<div class="min-w-0">
									<p class="text-sm font-semibold text-white/90">Auto-DJ</p>
									<p class="mt-1 text-xs leading-relaxed text-white/50">
										Smart mix — automatic, fades always on. Tracks start on their own and blend into
										the next one, so the room never goes quiet.
									</p>
								</div>
							</div>
						</section>

						<!-- Audio diagnostics -->
						<section aria-labelledby="settings-audio-title" class="panel rounded-[28px] p-5 lg:p-6">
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
						<section aria-label="System integration" class="panel rounded-[28px] p-5 lg:p-6">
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
						<section aria-labelledby="settings-audit-title" class="panel rounded-[28px] p-5 lg:p-6">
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
											<span class="mt-1.5 h-1.5 w-1.5 shrink-0 rounded-full bg-fuchsia-400/70"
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
			</main>

			<!-- Right column: Up next (always visible on desktop, all workspaces) -->
			<aside
				aria-label="Up next"
				class="hidden w-[330px] shrink-0 flex-col border-l border-white/[0.07] bg-[#0a0812]/60 lg:flex"
			>
				<header
					class="flex shrink-0 items-start justify-between gap-3 border-b border-white/[0.07] px-5 py-4"
				>
					<div class="min-w-0">
						<div class="flex items-center gap-2">
							<h2 class="text-base font-extrabold tracking-tight text-white">Up next</h2>
							<span
								class="inline-flex h-6 min-w-6 items-center justify-center rounded-full border border-white/[0.08] bg-white/[0.05] px-2 text-[11px] font-bold text-white/70 tabular-nums"
								title="{pendingProposals.length} queued"
							>
								{pendingProposals.length}
							</span>
						</div>
						<p class="mt-1 text-[11.5px] leading-relaxed text-white/45">
							Fair queue · {fairQueueHint}
						</p>
					</div>
					<span class="{ICON_TILE} h-9 w-9 rounded-xl text-sky-200">
						<ListMusic class="h-4 w-4" />
					</span>
				</header>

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
						{#each pendingProposals as proposal, index (proposal.proposal_id)}
							<li
								class="rise-in flex items-center gap-3 rounded-2xl border px-2.5 py-2.5 transition duration-150 {index ===
								0
									? 'border-fuchsia-300/20 bg-fuchsia-500/[0.06]'
									: 'border-transparent bg-white/[0.03] hover:border-white/[0.07] hover:bg-white/[0.05]'}"
							>
								<span
									class="w-5 shrink-0 text-center font-mono text-[11px] font-bold text-white/35 tabular-nums"
								>
									{String(index + 1).padStart(2, '0')}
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
										<span class="shrink-0 text-white/25">·</span>
										<span class="shrink-0 tabular-nums">
											{proposal.played_count ?? 0} played
										</span>
									</p>
									{#if index === 0}
										<span
											class="mt-1 inline-flex items-center gap-1 text-[10px] font-bold tracking-[0.12em] text-fuchsia-200 uppercase"
										>
											<span class="h-1 w-1 rounded-full bg-fuchsia-300"></span>
											up next
										</span>
									{/if}
								</div>
							</li>
						{/each}
					</ol>
				{/if}
			</aside>
		</div>
	</div>
</div>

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
