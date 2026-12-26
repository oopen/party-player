<script lang="ts">
	import { onMount, tick } from 'svelte';
	import {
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
		Power,
		QrCode,
		Radio,
		RefreshCw,
		Search,
		Settings,
		SkipForward,
		Sparkles,
		Square,
		TriangleExclamationPoint,
		Users,
		Vote,
		Wifi,
		X
	} from '@lucide/svelte';
	import {
		approveJoin,
		errorMessage,
		formatDuration,
		getAppInfo,
		getCurrentWaveform,
		getPlaybackStatus,
		getRuntimeStatus,
		getSnapshot,
		kickParticipant,
		openKioskWindow,
		openSkipVote,
		pausePlayback,
		publicInviteUrl,
		rejectJoin,
		resumePlayback,
		seekPlayback,
		setJoinPolicy,
		setPlaybackVolume,
		skipCurrent,
		startParty,
		stopParty,
		subscribePartyEvents,
		type AppInfo,
		type JoinPolicy,
		type PartySnapshot,
		type PlaybackStatus,
		type RuntimeStatus,
		type Waveform
	} from '../lib/api';
	import { EYEBROW, ICON_TILE, artworkGradient, buttonClass, clamp01, initials } from '../lib/ui';
	import { toasts } from '../lib/toast.svelte';
	import Avatar from '../lib/components/Avatar.svelte';
	import MusicSearchSheet from '../lib/components/MusicSearchSheet.svelte';
	import SettingsSheet from '../lib/components/SettingsSheet.svelte';
	import Toasts from '../lib/components/Toasts.svelte';
	import VolumeControl from '../lib/components/VolumeControl.svelte';

	type AudioState = 'playing' | 'paused' | 'loading' | 'idle';

	const POLICY_LABEL: Record<JoinPolicy, string> = {
		open: 'Open',
		approval_required: 'Approval required',
		closed: 'Closed'
	};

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

	let audioBusy = $state(false);
	let skipBusy = $state(false);
	let actionBusy = $state(false);
	let runtimeBusy = $state(false);
	let settingsOpen = $state(false);
	let searchOpen = $state(false);
	let settingsBtnEl = $state<HTMLButtonElement | null>(null);
	let showLanInvite = $state(false);
	let skipVoteBusy = $state(false);
	let seekBusy = $state(false);
	let scrubValue = $state<number | null>(null);
	let waveform = $state<Waveform | null>(null);
	let waveformTimer: ReturnType<typeof setInterval> | undefined;

	let volume = $state(1);
	let volumeDirty = $state(false);
	let volumeTimer: ReturnType<typeof setTimeout> | undefined;
	let volumeCommitSeq = 0;

	let awaitingAudio = $state(false);
	let awaitTimer: ReturnType<typeof setTimeout> | undefined;
	let lastTrackId: string | null = null;

	let clockNow = $state(Date.now());
	let anchorPos = $state<number | null>(null);
	let anchorAt = $state(0);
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
	const members = $derived(snapshot?.members ?? []);
	const pendingJoins = $derived(snapshot?.pending_joins ?? []);
	const pendingProposals = $derived(snapshot?.pending_proposals ?? []);
	const joinPolicy = $derived<JoinPolicy>(snapshot?.join_policy ?? 'open');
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
	const localBaseUrl = $derived(
		guestInfo?.local_url ?? runtime?.info?.local_url ?? ''
	);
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
	const currentThumb = $derived(
		current && localBaseUrl
			? `${localBaseUrl.replace(/\/+$/, '')}/api/thumbnail/${encodeURIComponent(current.provider)}/${encodeURIComponent(current.source_id)}`
			: null
	);
	const canStartSkipVote = $derived(Boolean(current) && !skip?.open);

	function thumbUrl(base: string, provider?: string, sourceId?: string): string | null {
		if (!base || !provider || !sourceId) return null;
		return `${base.replace(/\/+$/, '')}/api/thumbnail/${encodeURIComponent(provider)}/${encodeURIComponent(sourceId)}`;
	}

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

	const queueContext = $derived.by(() => {
		const round = snapshot?.current_round?.number ?? null;
		const nextName = pendingProposals[0]?.display_name ?? null;
		if (round != null) {
			return nextName ? `Round ${round} · next: ${nextName}` : `Round ${round} · queue empty`;
		}
		if (nextName) return `Starting soon · next: ${nextName}`;
		return 'Waiting for the first track';
	});

	const yesPct = $derived(
		skip && skip.eligible_voters > 0
			? Math.min(100, Math.round((skip.yes_votes / skip.eligible_voters) * 100))
			: 0
	);

	const showSkipPill = $derived(
		Boolean(skip && (skip.open || skip.outcome === 'passed' || skip.outcome === 'rejected'))
	);

	const nameById = $derived(
		new Map(members.map((member) => [member.participant, member.display_name]))
	);
	const roundOrder = $derived(
		(snapshot?.current_round?.eligible_order ?? []).map((id) => ({
			id,
			name: nameById.get(id) ?? 'Guest'
		}))
	);

	const skipLabel = $derived.by(() => {
		if (!skip) return '';
		if (skip.open) return 'Skip vote open';
		if (skip.outcome === 'passed') return 'Skip vote passed';
		if (skip.outcome === 'rejected') return 'Skip vote rejected';
		return 'Skip vote expired';
	});

	const skipTone = $derived.by<'open' | 'passed' | 'rejected'>(() => {
		if (!skip || skip.open) return 'open';
		return skip.outcome === 'passed' ? 'passed' : 'rejected';
	});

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
		const tickTimer = setInterval(() => {
			if (anchorRunning) clockNow = Date.now();
		}, 250);
		return () => {
			disposed = true;
			clearInterval(pollTimer);
			clearInterval(tickTimer);
			if (awaitTimer) clearTimeout(awaitTimer);
			if (volumeTimer) clearTimeout(volumeTimer);
			if (waveformTimer) clearInterval(waveformTimer);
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

	async function refreshWaveform(playbackId: string) {
		try {
			const next = await getCurrentWaveform();
			if (!disposed && next.playback_id === playbackId) {
				waveform = next;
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
			bootError = errorMessage(err);
		} finally {
			booted = true;
			booting = false;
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
	// Actions
	// -----------------------------------------------------------------------

	async function togglePlayback() {
		if (audioBusy || !playback?.playing) return;
		const resuming = playback.paused;
		audioBusy = true;
		try {
			const status = resuming ? await resumePlayback() : await pausePlayback();
			applyPlayback(status);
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

	async function seekTo(position: number) {
		if (!current || seekBusy || audioState === 'loading') return;
		const target = Math.max(0, durationSecs ? Math.min(position, durationSecs) : position);
		seekBusy = true;
		scrubValue = target;
		try {
			const status = await seekPlayback(target);
			applyPlayback(status);
		} catch (err) {
			toasts.error("Couldn't move in the track", err);
		} finally {
			scrubValue = null;
			seekBusy = false;
		}
	}

	function seekFromPointer(event: MouseEvent, container: HTMLElement) {
		if (!durationSecs) return;
		const rect = container.getBoundingClientRect();
		if (rect.width <= 0) return;
		const ratio = Math.min(1, Math.max(0, (event.clientX - rect.left) / rect.width));
		void seekTo(ratio * durationSecs);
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

	async function startPartyAction() {
		if (runtimeBusy) return;
		runtimeBusy = true;
		try {
			runtime = await startParty();
			toasts.success('Party started');
		} catch (err) {
			toasts.error("Couldn't start the party", err);
		} finally {
			runtimeBusy = false;
		}
	}

	async function stopPartyAction() {
		if (runtimeBusy) return;
		runtimeBusy = true;
		try {
			runtime = await stopParty();
			toasts.info('Party stopped');
		} catch (err) {
			toasts.error("Couldn't stop the party", err);
		} finally {
			runtimeBusy = false;
		}
	}

	async function restartPartyAction() {
		if (runtimeBusy) return;
		runtimeBusy = true;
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
			runtimeBusy = false;
		}
	}

	async function openKiosk() {
		try {
			await openKioskWindow();
		} catch (err) {
			toasts.error("Couldn't open the party screen", err);
		}
	}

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

	async function kickGuest(participant: string): Promise<void> {
		if (actionBusy) return;
		actionBusy = true;
		try {
			snapshot = await kickParticipant(participant);
			toasts.info('Guest removed from the party');
		} catch (err) {
			toasts.error("Couldn't remove that guest", err);
		} finally {
			actionBusy = false;
		}
	}

	function openSettings() {
		settingsOpen = true;
	}

	function closeSettings() {
		settingsOpen = false;
		void tick().then(() => settingsBtnEl?.focus());
	}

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
		content="Party Player host console — invite guests with a QR code, watch the queue and keep the music flowing."
	/>
</svelte:head>

<div class="relative min-h-screen overflow-x-clip">
	<div
		class="mx-auto flex min-h-screen w-full max-w-[1680px] flex-col px-4 pb-8 sm:px-6 lg:px-8 xl:px-10"
	>
		<!-- Header -->
		<header class="flex flex-wrap items-center gap-x-4 gap-y-3 py-5 lg:py-6">
			<div class="flex min-w-0 flex-1 items-center gap-3.5">
				<div class="brand-mark">
					<Disc3 class="h-[22px] w-[22px]" strokeWidth={2.2} />
				</div>
				<div class="min-w-0 leading-tight">
					<p class="text-[10.5px] font-bold tracking-[0.22em] text-white/40 uppercase">
						Party Player
					</p>
					<h1 class="mt-1 truncate text-xl font-extrabold tracking-tight text-white sm:text-[22px]">
						{#if snapshot}
							{partyName}
						{:else}
							<span class="skeleton inline-block h-6 w-40 rounded-full align-middle"></span>
						{/if}
					</h1>
				</div>
			</div>

			<div class="flex flex-wrap items-center justify-end gap-2">
				{#if runtime}
					{#if liveState === 'live'}
						<span
							class="inline-flex h-9 items-center gap-2 rounded-full border border-emerald-400/25 bg-emerald-500/10 px-3.5 text-[13px] font-semibold text-emerald-100"
							title="The party is live"
						>
							<span class="live-dot h-1.5 w-1.5 rounded-full bg-emerald-400"></span>
							Live
						</span>
					{:else if liveState === 'starting'}
						<span
							class="inline-flex h-9 items-center gap-2 rounded-full border border-amber-300/25 bg-amber-400/10 px-3.5 text-[13px] font-semibold text-amber-100"
							title="Opening the guest server"
						>
							<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
							Starting…
						</span>
					{:else}
						<span
							class="inline-flex h-9 items-center gap-2 rounded-full border border-white/[0.08] bg-white/[0.04] px-3.5 text-[13px] font-semibold text-white/50"
							title="The party is stopped"
						>
							<span class="h-1.5 w-1.5 rounded-full bg-white/30"></span>
							Offline
						</span>
					{/if}

					{#if runtime.tunnel.active}
						<button
							type="button"
							class={buttonClass('sky', 'sm')}
							onclick={() => {
								if (publicUrl) void copyText(publicUrl, 'Public invite link');
							}}
							title={publicUrl
								? 'Reachable from the Internet — copy the public invite link'
								: 'Reachable from the Internet'}
							aria-label="Internet — copy public invite link"
						>
							<Globe class="h-4 w-4" />
							Internet
							{#if publicUrl}
								<Copy class="h-3 w-3 opacity-60" />
							{/if}
						</button>
					{:else}
						<span
							class="inline-flex h-9 items-center gap-2 rounded-full border border-white/[0.08] bg-white/[0.04] px-3.5 text-[13px] font-semibold text-white/55"
							title="Guests on this Wi-Fi can join"
						>
							<Wifi class="h-3.5 w-3.5" />
							Local only
						</span>
					{/if}
				{:else if !booted}
					<span class="skeleton h-9 w-20 rounded-full"></span>
					<span class="skeleton h-9 w-28 rounded-full"></span>
				{/if}

				<button
					type="button"
					class={buttonClass('primary', 'sm')}
					onclick={() => (searchOpen = true)}
					title="Search YouTube and SoundCloud and add a track to the queue"
				>
					<Search class="h-4 w-4" />
					<span class="hidden sm:inline">Add music</span>
				</button>

				<button
					type="button"
					class={buttonClass('secondary', 'sm')}
					onclick={() => void openKiosk()}
					title="Open the read-only party screen in a second window"
				>
					<Monitor class="h-4 w-4" />
					<span class="hidden sm:inline">Party screen</span>
				</button>

				<button
					bind:this={settingsBtnEl}
					type="button"
					class={buttonClass('secondary', 'icon')}
					onclick={openSettings}
					aria-label="Settings"
					aria-haspopup="dialog"
					aria-expanded={settingsOpen}
					title="Settings"
				>
					<Settings class="h-[18px] w-[18px]" />
				</button>

				{#if runtime?.active}
					<button
						type="button"
						class={buttonClass('danger', 'sm')}
						onclick={() => void stopPartyAction()}
						disabled={runtimeBusy}
						title="Stop the party and close guest access"
					>
						{#if runtimeBusy}
							<LoaderCircle class="h-4 w-4 animate-spin" />
						{:else}
							<Square class="h-3.5 w-3.5 fill-current" />
						{/if}
						Stop party
					</button>
				{:else}
					<button
						type="button"
						class={buttonClass('primary', 'sm')}
						onclick={() => void startPartyAction()}
						disabled={runtimeBusy || !booted}
						title="Start the party and open guest access"
					>
						{#if runtimeBusy}
							<LoaderCircle class="h-4 w-4 animate-spin" />
						{:else}
							<Power class="h-4 w-4" />
						{/if}
						Start party
					</button>
				{/if}
			</div>
		</header>

		{#if !booted}
			<!-- Loading skeleton -->
			<div
				class="grid flex-1 grid-cols-1 gap-5 lg:grid-cols-[minmax(0,1.6fr)_minmax(330px,1fr)] lg:gap-6"
				aria-busy="true"
				aria-label="Loading party"
			>
				<div class="skeleton h-[440px] rounded-[32px] lg:col-start-1 lg:row-start-1"></div>
				<div class="skeleton h-[440px] rounded-[32px] lg:col-start-2 lg:row-start-1"></div>
				<div class="skeleton h-[300px] rounded-[32px] lg:col-start-1 lg:row-start-2"></div>
				<div class="skeleton h-[300px] rounded-[32px] lg:col-start-2 lg:row-start-2"></div>
			</div>
		{:else if bootError && !snapshot}
			<!-- Boot error -->
			<div class="flex flex-1 items-center justify-center py-10">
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
			<!-- Main grid -->
			<div
				class="grid flex-1 grid-cols-1 items-stretch gap-5 lg:grid-cols-[minmax(0,1.6fr)_minmax(330px,1fr)] lg:gap-6"
			>
				<!-- HERO: Now playing -->
				<section
					aria-label="Now playing"
					class="panel isolate flex h-full min-h-[440px] flex-col overflow-hidden rounded-[32px] p-5 sm:p-7 lg:col-start-1 lg:row-start-1 lg:p-8"
				>
					<div
						class="pointer-events-none absolute -top-44 -right-28 -z-10 h-[460px] w-[460px] rounded-full"
						style="background: radial-gradient(circle, rgba(217,70,239,0.16), transparent 68%)"
					></div>
					<div
						class="pointer-events-none absolute -bottom-52 -left-24 -z-10 h-[420px] w-[420px] rounded-full"
						style="background: radial-gradient(circle, rgba(124,58,237,0.18), transparent 68%)"
					></div>

					<div class="flex flex-wrap items-center justify-between gap-2.5">
						<div class="flex flex-wrap items-center gap-2">
							<span
								class="inline-flex h-8 items-center gap-2 rounded-full border border-fuchsia-300/20 bg-fuchsia-500/10 px-3 text-[11px] font-bold tracking-[0.16em] text-fuchsia-100 uppercase"
							>
								<Radio class="h-3.5 w-3.5" />
								Now playing
							</span>
							{#if current}
								<span
									class="inline-flex h-8 items-center rounded-full border border-white/[0.08] bg-white/[0.04] px-3 text-xs font-semibold text-white/60"
								>
									Round {current.round}
								</span>
								<span
									class="inline-flex h-8 items-center rounded-full border border-white/[0.08] bg-white/[0.04] px-3 text-xs font-semibold text-white/60"
								>
									{current.provider === 'soundcloud'
										? 'SoundCloud'
										: current.provider === 'youtube'
											? 'YouTube'
											: current.provider}
								</span>
							{/if}
						</div>

						{#if showSkipPill && skip}
							<div
								class="flex items-center gap-2 rounded-full border px-3 py-1.5 text-xs font-semibold {skipTone ===
								'passed'
									? 'border-emerald-400/25 bg-emerald-500/10 text-emerald-100'
									: skipTone === 'rejected'
										? 'border-rose-400/25 bg-rose-500/10 text-rose-100'
										: 'border-violet-300/25 bg-violet-500/10 text-violet-100'}"
								title="{skip.yes_votes} yes · {skip.no_votes} no · {skip.votes_cast} of {skip.eligible_voters} voted"
							>
								<Vote class="h-3.5 w-3.5" />
								<span>{skipLabel}</span>
								<span class="text-white/35">·</span>
								<span class="tabular-nums">{skip.yes_votes}/{skip.eligible_voters} yes</span>
								{#if skip.open}
									<span
										class="ml-0.5 hidden h-1.5 w-12 overflow-hidden rounded-full bg-white/10 sm:inline-block"
									>
										<span
											class="block h-full rounded-full bg-emerald-400 transition-[width] duration-500"
											style="width: {yesPct}%"
										></span>
									</span>
								{/if}
							</div>
						{/if}
					</div>

					{#if current}
						<div
							class="mt-7 flex flex-1 flex-col gap-7 sm:flex-row sm:items-center sm:gap-8 lg:mt-8"
						>
							<!-- Artwork -->
							<div
								class="relative mx-auto w-40 shrink-0 sm:mx-0 sm:w-44 lg:w-52 xl:w-56"
								aria-hidden="true"
							>
								<div
									class="relative aspect-square overflow-hidden rounded-[30px] shadow-[0_30px_60px_-25px_rgba(0,0,0,0.85)] ring-1 ring-white/15"
									style="background-image: {artworkGradient(current.participant || current.title)}"
								>
									<div
										class="absolute inset-0 bg-[radial-gradient(120%_90%_at_18%_10%,rgba(255,255,255,0.38),transparent_55%)]"
									></div>
									<div
										class="absolute inset-0 bg-[radial-gradient(90%_70%_at_85%_95%,rgba(0,0,0,0.35),transparent_60%)]"
									></div>
									<span
										class="absolute inset-0 flex items-center justify-center text-[5.5rem] leading-none font-black tracking-tighter text-white/95 uppercase drop-shadow-[0_6px_20px_rgba(0,0,0,0.35)] select-none"
									>
										{initials(current.display_name ?? current.participant)}
									</span>
									{#if currentThumb}
										<img
											src={currentThumb}
											alt=""
											class="absolute inset-0 h-full w-full object-cover"
											onerror={(event) => {
												(event.currentTarget as HTMLImageElement).style.display = 'none';
											}}
										/>
									{/if}
									{#if audioState === 'playing'}
										<div
											class="absolute right-4 bottom-4 flex h-7 items-end gap-1"
											aria-hidden="true"
										>
											{#each [0, 1, 2, 3] as bar (bar)}
												<span
													class="eq-bar h-full w-1 rounded-full bg-white/90"
													style="animation-delay: {bar * 0.16}s"
												></span>
											{/each}
										</div>
									{:else}
										<div
											class="absolute right-4 bottom-4 flex h-7 w-7 items-center justify-center rounded-full bg-black/25 text-white/80"
										>
											<Disc3 class="h-4 w-4 {audioState === 'loading' ? 'spin-slow' : ''}" />
										</div>
									{/if}
								</div>
							</div>

							<!-- Track details + controls -->
							<div class="min-w-0 flex-1">
								<h2
									class="line-clamp-3 text-[clamp(2rem,3.7vw,4.25rem)] leading-[1.02] font-extrabold tracking-[-0.035em] text-balance [overflow-wrap:anywhere] text-white"
									title={current.title}
								>
									{current.title}
								</h2>
								<div
									class="mt-4 flex flex-wrap items-center gap-x-2.5 gap-y-1.5 text-sm text-white/55"
								>
									<Avatar name={current.display_name ?? current.participant ?? 'Guest'} size="sm" />
									<span>
										Proposed by
										<span class="font-semibold text-white/90">
											{current.display_name ?? 'a guest'}
										</span>
									</span>
								</div>

								<!-- Progress + waveform -->
								<div class="mt-6">
									{#if waveformPeaks.length > 0 && durationSecs}
										<button
											type="button"
											class="relative block h-14 w-full cursor-pointer select-none overflow-hidden rounded-xl"
											aria-label="Seek in track"
											title="Click the waveform to jump in the track"
											onclick={(event) => seekFromPointer(event, event.currentTarget)}
										>
											<svg
												viewBox="0 0 {waveformPeaks.length} 1"
												preserveAspectRatio="none"
												class="h-full w-full"
												aria-hidden="true"
											>
												{#each waveformPeaks as peak, index (index)}
													<rect
														x={index + 0.14}
														y={1 - Math.max(0.06, Math.min(1, peak))}
														width="0.72"
														height={Math.max(0.06, Math.min(1, peak))}
														fill={index / waveformPeaks.length <= progressPct / 100
															? 'rgba(232,121,249,0.95)'
															: 'rgba(255,255,255,0.18)'}
													/>
												{/each}
											</svg>
											<span
												class="pointer-events-none absolute inset-y-0 w-px bg-white/80"
												style="left: {progressPct}%"
											></span>
										</button>
									{:else}
										<button
											type="button"
											class="relative block h-2 w-full overflow-hidden rounded-full bg-white/[0.09] {durationSecs
												? 'cursor-pointer'
												: 'cursor-default'}"
											aria-label="Track progress"
											title={durationSecs ? 'Click to jump in the track' : 'Track progress'}
											disabled={!durationSecs}
											onclick={(event) => {
												if (durationSecs) seekFromPointer(event, event.currentTarget);
											}}
										>
											{#if audioState === 'loading'}
												{#if playback?.preparing && playback.prepare_progress != null}
													<div
														class="bg-accent-gradient absolute inset-y-0 left-0 rounded-full transition-[width] duration-300"
														style="width: {Math.min(100, Math.max(0, playback.prepare_progress * 100))}%"
													></div>
												{:else}
													<div class="progress-indeterminate"></div>
												{/if}
											{:else if durationSecs}
												<div
													class="bg-accent-gradient absolute inset-y-0 left-0 rounded-full transition-[width] duration-200"
													style="width: {progressPct}%"
												></div>
											{/if}
										</button>
									{/if}
									<input
										type="range"
										class="range mt-2 h-5 w-full cursor-pointer"
										min="0"
										max={durationSecs ?? 1}
										step="0.5"
										value={Math.min(displayPosition ?? 0, durationSecs ?? 1)}
										disabled={!durationSecs || seekBusy || audioState === 'loading'}
										aria-label="Track position"
										oninput={(event) => {
											scrubValue = Number((event.currentTarget as HTMLInputElement).value);
										}}
										onchange={(event) => {
											const target = Number((event.currentTarget as HTMLInputElement).value);
											void seekTo(target);
										}}
									/>
									<div class="mt-1 flex items-center justify-between gap-3 text-xs">
										<span class="font-mono text-[12px] text-white/70 tabular-nums">
											{displayPosition != null ? formatDuration(displayPosition) : '0:00'} / {durationSecs
												? formatDuration(durationSecs)
												: '—'}
										</span>
										<span
											class="inline-flex items-center gap-1.5 font-semibold {audioState ===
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
								</div>

								<!-- Controls -->
								<div class="mt-6 flex flex-wrap items-center gap-x-3 gap-y-4">
									{#if audioState === 'playing' || audioState === 'paused'}
										<button
											type="button"
											class="bg-accent-gradient flex h-14 w-14 shrink-0 items-center justify-center rounded-full text-white shadow-[0_16px_40px_-12px_rgba(217,70,239,0.8)] transition duration-150 hover:brightness-110 focus-visible:ring-2 focus-visible:ring-fuchsia-300 focus-visible:ring-offset-2 focus-visible:ring-offset-[#0b0912] focus-visible:outline-none active:scale-95 disabled:opacity-50"
											onclick={() => void togglePlayback()}
											disabled={audioBusy}
											aria-label={audioState === 'paused' ? 'Resume playback' : 'Pause playback'}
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
										title="Fade out and move on to the next track"
									>
										{#if skipBusy}
											<LoaderCircle class="h-4 w-4 animate-spin" />
										{:else}
											<SkipForward class="h-4 w-4" />
										{/if}
										Skip track
									</button>

									{#if canStartSkipVote}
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

									<div class="ml-auto flex min-w-[190px] flex-1 items-center sm:max-w-[260px]">
										<VolumeControl
											value={volume}
											oninput={onVolumeInput}
											oncommit={() => void commitVolume()}
											label="Playback volume"
										/>
									</div>
								</div>
							</div>
						</div>
					{:else}
						<!-- Empty hero states -->
						<div
							class="flex flex-1 flex-col items-center justify-center px-2 py-10 text-center sm:py-14"
						>
							{#if runtime && !runtime.active}
								<div class="relative flex h-24 w-24 items-center justify-center">
									<div
										class="bg-accent-gradient absolute inset-0 rounded-[32px] opacity-25 hidden"
									></div>
									<div
										class="relative flex h-20 w-20 items-center justify-center rounded-[26px] border border-white/10 bg-white/[0.05] text-white/70"
									>
										<Power class="h-8 w-8" />
									</div>
								</div>
								<p class="{EYEBROW} mt-6">Party stopped</p>
								<h2
									class="mt-2 max-w-xl text-3xl font-extrabold tracking-tight text-balance text-white sm:text-4xl"
								>
									The party is taking a quick break
								</h2>
								<p class="mt-3 max-w-md text-sm leading-relaxed text-white/55">
									Start the party to open the guest invite, bring the music back and let everyone
									queue again.
								</p>
								<button
									type="button"
									class={buttonClass('primary', 'lg', 'mt-6')}
									onclick={() => void startPartyAction()}
									disabled={runtimeBusy}
								>
									{#if runtimeBusy}
										<LoaderCircle class="h-4 w-4 animate-spin" />
									{:else}
										<Power class="h-4 w-4" />
									{/if}
									Start party
								</button>
							{:else if pendingProposals.length > 0}
								<div class="relative flex h-24 w-24 items-center justify-center">
									<div class="absolute inset-0 rounded-full bg-fuchsia-500/25 hidden"></div>
									<div
										class="relative flex h-20 w-20 items-center justify-center rounded-full border border-white/10 bg-white/[0.05]"
									>
										<LoaderCircle class="h-8 w-8 animate-spin text-fuchsia-200" />
									</div>
								</div>
								<p class="{EYEBROW} mt-6">Smart mix</p>
								<h2
									class="mt-2 max-w-xl text-3xl font-extrabold tracking-tight text-balance text-white sm:text-4xl"
								>
									Cueing up the next track…
								</h2>
								<p class="mt-3 max-w-md text-sm leading-relaxed text-white/55">
									<span class="font-semibold text-white/85">{pendingProposals[0].title}</span> by
									{pendingProposals[0].display_name} starts automatically in a moment.
								</p>
							{:else}
								<div class="relative">
									<div
										class="bg-accent-gradient absolute -inset-6 -z-10 rounded-full opacity-30 hidden"
									></div>
									<div
										class="relative flex h-24 w-24 items-center justify-center rounded-[30px] border border-white/10 bg-white/[0.05] text-white/85 shadow-2xl"
									>
										<QrCode class="h-10 w-10" />
									</div>
								</div>
								<p class="{EYEBROW} mt-7">Waiting for the first track</p>
								<h2
									class="mt-2 max-w-2xl text-[clamp(2rem,3.3vw,3.5rem)] leading-[1.03] font-extrabold tracking-[-0.03em] text-balance text-white"
								>
									Scan the QR to propose the first track
								</h2>
								<p class="mt-4 max-w-md text-sm leading-relaxed text-white/55">
									Guests join from their phone, search YouTube or SoundCloud and drop a song in the queue.
									Playback starts all by itself.
								</p>
								<div
									class="mt-6 inline-flex items-center gap-2 rounded-full border border-white/[0.08] bg-white/[0.04] px-4 py-2 text-xs font-medium text-white/55"
								>
									<Sparkles class="h-3.5 w-3.5 text-fuchsia-200" />
									One scan · no app · no sign-up
								</div>
							{/if}
						</div>
					{/if}
				</section>

				<!-- INVITE -->
				<section
					aria-label="Invite guests"
					class="panel flex h-full flex-col overflow-hidden rounded-[32px] p-5 sm:p-6 lg:col-start-2 lg:row-start-1"
				>
					<div class="flex items-start justify-between gap-3">
						<div>
							<p class={EYEBROW}>Invite</p>
							<h2 class="mt-1 text-xl font-extrabold tracking-tight text-white">Scan to join</h2>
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
						<div class="relative mx-auto mt-4 w-full max-w-[244px]">
							<div
								class="pointer-events-none absolute -inset-5 -z-10 rounded-[40px]"
								style="background: radial-gradient(circle at 30% 20%, rgba(139,92,246,0.28), rgba(251,146,60,0.16) 55%, transparent 75%)"
							></div>
							<div
								class="qr-frame rounded-[24px] bg-white p-3 shadow-[0_24px_50px_-20px_rgba(0,0,0,0.8)] ring-1 ring-white/25"
							>
								{@html displayedQrSvg}
							</div>
						</div>
						<p class="mt-3 text-center text-[13px] text-white/50">
							{#if usingPublicInvite}
								Scan to join from anywhere — public OpenTunnel invite.
							{:else}
								Scan to join on this Wi-Fi — local invite.
							{/if}
						</p>

						<div class="mt-4 space-y-2">
							<div
								class="flex items-center gap-2 rounded-2xl border py-1.5 pr-1.5 pl-4 {usingPublicInvite
									? 'border-sky-400/25 bg-sky-500/[0.08]'
									: 'border-white/[0.07] bg-black/25'}"
							>
								<div class="min-w-0 flex-1">
									<p class="flex items-center gap-1.5 text-[10px] font-semibold tracking-[0.16em] uppercase {usingPublicInvite
										? 'text-sky-200/80'
										: 'text-white/35'}">
										{#if usingPublicInvite}
											<Globe class="h-3 w-3" />
											OpenTunnel link
										{:else}
											<Wifi class="h-3 w-3" />
											On this Wi-Fi
										{/if}
									</p>
									<p class="truncate font-mono text-[12.5px] text-white/85">
										{displayedInviteUrl}
									</p>
								</div>
								<button
									type="button"
									class={buttonClass(usingPublicInvite ? 'sky' : 'secondary', 'iconSm')}
									onclick={() =>
										void copyText(
											displayedInviteUrl,
											usingPublicInvite ? 'Public invite link' : 'Invite link'
										)}
									aria-label="Copy invite link"
									title="Copy invite link"
								>
									<Copy class="h-3.5 w-3.5" />
								</button>
							</div>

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

							{#if guestInfo.mdns_host}
								<p class="flex items-center gap-2 px-1 text-xs text-white/45">
									<Wifi class="h-3.5 w-3.5 shrink-0 text-white/35" />
									Also at
									<span class="truncate font-mono text-white/70">{guestInfo.mdns_host}</span>
								</p>
							{/if}
							{#if guestInfo.mdns_error}
								<p class="flex items-start gap-2 px-1 text-xs leading-relaxed text-amber-200/70">
									<TriangleExclamationPoint class="mt-0.5 h-3.5 w-3.5 shrink-0" />
									{guestInfo.mdns_error}
								</p>
							{/if}
							{#if guestInfo.screen_url}
								<button
									type="button"
									class="flex w-full items-center justify-center gap-1.5 rounded-xl border border-white/[0.07] bg-white/[0.03] px-3 py-2 text-[11.5px] font-semibold text-white/55 transition hover:bg-white/[0.06] hover:text-white"
									onclick={() => void copyText(guestInfo.screen_url!, 'TV screen link')}
								>
									<Monitor class="h-3.5 w-3.5" />
									Copy TV screen link
								</button>
							{/if}
						</div>
					{:else if runtime?.active}
						<div class="flex flex-1 flex-col items-center justify-center gap-4 py-10 text-center">
							<div class="relative flex h-40 w-40 items-center justify-center">
								<div class="skeleton absolute inset-0 rounded-[26px] opacity-60"></div>
								<LoaderCircle class="relative h-8 w-8 animate-spin text-fuchsia-200" />
							</div>
							<div>
								<p class="text-sm font-semibold text-white/85">Opening the guest server…</p>
								<p class="mt-1 max-w-[240px] text-xs leading-relaxed text-white/45">
									The invite code appears here as soon as it's ready.
								</p>
							</div>
							{#if runtime.error}
								<p
									class="max-w-[280px] rounded-2xl border border-rose-400/20 bg-rose-500/[0.08] px-3 py-2 text-xs leading-relaxed text-rose-100/85"
								>
									{runtime.error}
								</p>
							{/if}
						</div>
					{:else}
						<div class="flex flex-1 flex-col items-center justify-center gap-4 py-10 text-center">
							<div
								class="flex h-20 w-20 items-center justify-center rounded-[26px] border border-white/10 bg-white/[0.04] text-white/35"
							>
								<QrCode class="h-9 w-9" />
							</div>
							<div>
								<p class="text-sm font-semibold text-white/80">Invite opens with the party</p>
								<p class="mt-1 max-w-[250px] text-xs leading-relaxed text-white/45">
									Start the party and the QR code appears here, ready to scan.
								</p>
							</div>
							<button
								type="button"
								class={buttonClass('primary', 'md')}
								onclick={() => void startPartyAction()}
								disabled={runtimeBusy}
							>
								{#if runtimeBusy}
									<LoaderCircle class="h-4 w-4 animate-spin" />
								{:else}
									<Power class="h-4 w-4" />
								{/if}
								Start party
							</button>
						</div>
					{/if}
				</section>

				<!-- UP NEXT -->
				<section
					aria-label="Up next"
					class="panel flex h-full flex-col rounded-[32px] p-5 sm:p-6 lg:col-start-1 lg:row-start-2 lg:p-7"
				>
					<div class="flex items-start justify-between gap-3">
						<div class="flex min-w-0 items-center gap-3">
							<span class="{ICON_TILE} text-sky-200">
								<ListMusic class="h-5 w-5" />
							</span>
							<div class="min-w-0">
								<h2 class="text-lg font-extrabold tracking-tight text-white">Up next</h2>
								<p class="mt-0.5 truncate text-[13px] text-white/50">{queueContext}</p>
							</div>
						</div>
						<div class="flex shrink-0 items-center gap-2">
							<span
								class="inline-flex h-8 items-center rounded-full border border-white/[0.08] bg-white/[0.04] px-3 text-xs font-semibold text-white/60"
							>
								{pendingProposals.length} in queue
							</span>
							<button
								type="button"
								class={buttonClass('secondary', 'sm')}
								onclick={() => (searchOpen = true)}
								title="Search and add a track to the queue"
							>
								<Search class="h-3.5 w-3.5" />
								Add
							</button>
						</div>
					</div>

					{#if pendingProposals.length === 0}
						<div
							class="mt-5 flex flex-1 flex-col items-center justify-center rounded-2xl border border-dashed border-white/10 px-4 py-8 text-center"
						>
							<span
								class="flex h-11 w-11 items-center justify-center rounded-2xl bg-white/[0.04] text-white/35"
							>
								<ListMusic class="h-5 w-5" />
							</span>
							<p class="mt-3 text-sm font-semibold text-white/80">The queue is empty</p>
							<p class="mt-1 max-w-xs text-xs leading-relaxed text-white/45">
								Scan the QR code to add a track. It starts automatically once it's first in line.
							</p>
						</div>
					{:else}
						<ol class="mt-5 -mr-1 max-h-[356px] space-y-2 overflow-y-auto pr-1">
							{#each pendingProposals as proposal, index (proposal.proposal_id)}
								<li
									class="rise-in flex items-center gap-3 rounded-2xl border border-transparent bg-white/[0.035] px-2.5 py-2 transition duration-150 hover:border-white/[0.07] hover:bg-white/[0.055]"
								>
									<div class="relative flex h-12 w-12 shrink-0 items-center justify-center overflow-hidden rounded-xl bg-gradient-to-br from-violet-600/45 to-fuchsia-600/35 font-mono text-[12px] font-bold {index ===
									0
										? 'text-white ring-1 ring-fuchsia-300/50'
										: 'text-white/55'}">
										{String(index + 1).padStart(2, '0')}
										{#if thumbUrl(localBaseUrl, proposal.provider, proposal.source_id)}
											<img
												src={thumbUrl(localBaseUrl, proposal.provider, proposal.source_id)}
												alt=""
												loading="lazy"
												class="absolute inset-0 h-full w-full object-cover"
												onerror={(event) => {
													(event.currentTarget as HTMLImageElement).style.display = 'none';
												}}
											/>
										{/if}
									</div>
									<div class="min-w-0 flex-1">
										<p
											class="truncate text-[15px] font-semibold text-white/95"
											title={proposal.title}
										>
											{proposal.title}
										</p>
										<div class="mt-1 flex items-center gap-2 text-xs text-white/45">
											<Avatar name={proposal.display_name} size="xs" />
											<span class="truncate">{proposal.display_name}</span>
											{#if proposal.played_count != null}
												<span class="shrink-0 text-white/30">
													· {proposal.played_count} played
												</span>
											{/if}
											{#if index === 0}
												<span class="inline-flex shrink-0 items-center gap-1 text-fuchsia-200/90">
													<span class="h-1 w-1 rounded-full bg-fuchsia-300"></span>
													up next
												</span>
											{/if}
										</div>
									</div>
								</li>
							{/each}
						</ol>
					{/if}
				</section>

				<!-- GUESTS -->
				<section
					aria-label="Guests"
					class="panel flex h-full flex-col rounded-[32px] p-5 sm:p-6 lg:col-start-2 lg:row-start-2 lg:p-7"
				>
					<div class="flex items-start justify-between gap-3">
						<div class="flex min-w-0 items-center gap-3">
							<span class="{ICON_TILE} text-violet-200">
								<Users class="h-5 w-5" />
							</span>
							<div class="min-w-0">
								<h2 class="text-lg font-extrabold tracking-tight text-white">In the room</h2>
								<p class="mt-0.5 truncate text-[13px] text-white/50">
									{#if members.length === 0}
										No one yet
									{:else}
										{members.length} {members.length === 1 ? 'guest' : 'guests'} here
									{/if}
									· Joining: {POLICY_LABEL[joinPolicy].toLowerCase()}
								</p>
							</div>
						</div>
						{#if members.length > 0}
							<div class="flex shrink-0 -space-x-2" aria-hidden="true">
								{#each members.slice(0, 4) as member (member.participant)}
									<Avatar name={member.display_name} size="sm" class="ring-2 ring-[#100c18]" />
								{/each}
								{#if members.length > 4}
									<span
										class="inline-flex h-7 w-7 items-center justify-center rounded-full bg-white/[0.08] text-[10px] font-bold text-white/65 ring-2 ring-[#100c18]"
									>
										+{members.length - 4}
									</span>
								{/if}
							</div>
						{/if}
					</div>

					{#if pendingJoins.length > 0}
						<div class="mt-5 rounded-2xl border border-amber-300/20 bg-amber-400/[0.07] p-3">
							<div class="flex items-center justify-between gap-2 px-1">
								<p class="text-[11px] font-bold tracking-[0.14em] text-amber-100/85 uppercase">
									Wants to join · {pendingJoins.length}
								</p>
								{#if joinPolicy !== 'approval_required'}
									<span class="text-[11px] text-amber-100/55">Joining automatically…</span>
								{/if}
							</div>
							<ul class="mt-2 space-y-1.5">
								{#each pendingJoins as request (request.participant)}
									<li class="rise-in flex items-center gap-2.5 rounded-xl bg-black/20 px-2.5 py-2">
										<Avatar name={request.display_name} size="sm" />
										<span class="min-w-0 flex-1 truncate text-sm font-semibold text-amber-50">
											{request.display_name}
										</span>
										{#if joinPolicy === 'approval_required'}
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
										{/if}
									</li>
								{/each}
							</ul>
						</div>
					{/if}

					<div class="mt-5 flex-1">
						{#if members.length === 0}
							<div
								class="flex h-full min-h-[128px] flex-col items-center justify-center rounded-2xl border border-dashed border-white/10 px-4 py-6 text-center"
							>
								<p class="text-sm font-semibold text-white/80">No guests yet</p>
								<p class="mt-1 max-w-xs text-xs leading-relaxed text-white/45">
									Scan the QR code and they'll show up here the moment they join.
								</p>
							</div>
						{:else}
							<ul class="flex flex-wrap gap-2">
								{#each members as member (member.participant)}
									<li
										class="rise-in inline-flex max-w-full items-center gap-2 rounded-full border border-white/[0.06] bg-white/[0.035] py-1 pr-1.5 pl-1.5"
									>
										<Avatar name={member.display_name} size="sm" />
										<span class="max-w-[140px] truncate text-[13px] font-semibold text-white/85">
											{member.display_name}
										</span>
										<span
											class="shrink-0 text-[10px] font-semibold text-white/35 tabular-nums"
											title="{member.played_count ?? 0} completed {member.played_count === 1
												? 'track'
												: 'tracks'}"
										>
											{member.played_count ?? 0} played
										</span>
										<span
											class="inline-flex h-6 min-w-6 items-center justify-center rounded-full px-1.5 text-[11px] font-bold tabular-nums {member.pending_count >
											0
												? 'bg-fuchsia-500/20 text-fuchsia-100'
												: 'bg-white/[0.06] text-white/35'}"
											title="{member.pending_count} {member.pending_count === 1
												? 'track'
												: 'tracks'} queued"
										>
											{member.pending_count}
										</span>
									</li>
								{/each}
							</ul>
						{/if}
					</div>

					<div class="mt-5 border-t border-white/[0.06] pt-4">
						{#if roundOrder.length > 0}
							<p class={EYEBROW}>Fair next-up order</p>
							<div class="mt-2.5 flex flex-wrap gap-2">
								{#each roundOrder.slice(0, 6) as entry, index (entry.id)}
									<span
										class="inline-flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-xs font-medium {entry.id ===
										current?.participant
											? 'border-fuchsia-300/35 bg-fuchsia-500/15 text-white'
											: 'border-white/[0.07] bg-white/[0.035] text-white/55'}"
									>
										<span class="font-mono text-[10px] text-fuchsia-200/75">{index + 1}</span>
										{entry.name}
									</span>
								{/each}
								{#if roundOrder.length > 6}
									<span class="text-xs text-white/35">+{roundOrder.length - 6}</span>
								{/if}
							</div>
						{:else}
							<p class="text-xs leading-relaxed text-white/40">
								The queue re-ranks by tracks played: guests with fewer played tracks go first, and
								newcomers jump ahead. Only completed tracks count.
							</p>
						{/if}
					</div>
				</section>
			</div>
		{/if}
	</div>
</div>

<Toasts />

<MusicSearchSheet
	open={searchOpen}
	localUrl={localBaseUrl || null}
	onclose={() => (searchOpen = false)}
	onadded={(next) => {
		snapshot = next;
	}}
/>

<SettingsSheet
	open={settingsOpen}
	{snapshot}
	{runtime}
	{appInfo}
	{volume}
	{actionBusy}
	{runtimeBusy}
	onclose={closeSettings}
	onvolumeinput={onVolumeInput}
	onvolumecommit={() => void commitVolume()}
	onpolicy={changePolicy}
	onapprove={approveGuest}
	onreject={rejectGuest}
	onkick={kickGuest}
	onstart={() => void startPartyAction()}
	onstop={() => void stopPartyAction()}
	onrestart={() => void restartPartyAction()}
	oncopy={(value, label) => void copyText(value, label)}
/>
