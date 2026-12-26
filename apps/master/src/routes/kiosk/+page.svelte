<script lang="ts">
	import { onMount } from 'svelte';
	import {
		Clock,
		Disc3,
		Globe,
		ListMusic,
		LoaderCircle,
		Maximize2,
		Power,
		QrCode,
		Radio,
		Users,
		Vote,
		Wifi
	} from '@lucide/svelte';
	import {
		formatDuration,
		getCurrentWaveform,
		getPlaybackStatus,
		getPresence,
		publicInviteUrl,
		getRuntimeStatus,
		getSnapshot,
		subscribePartyEvents,
		type GuestPresence,
		type PartySnapshot,
		type PlaybackStatus,
		type RuntimeStatus
	} from '../../lib/api';
	import { EYEBROW } from '../../lib/ui';
	import Avatar from '../../lib/components/Avatar.svelte';
	import NowPlayingBackdrop from '../../lib/components/NowPlayingBackdrop.svelte';
	import TrackThumb from '../../lib/components/TrackThumb.svelte';
	import Waveform from '../../lib/components/Waveform.svelte';

	type AudioState = 'playing' | 'paused' | 'loading' | 'idle';

	let snapshot = $state<PartySnapshot | null>(null);
	let runtime = $state<RuntimeStatus | null>(null);
	let playback = $state<PlaybackStatus | null>(null);
	let presence = $state<GuestPresence[] | null>(null);
	let connected = $state(false);
	let now = $state(new Date());
	let clockNow = $state(Date.now());
	let anchorPos = $state<number | null>(null);
	let anchorAt = $state(0);
	let anchorRunning = $state(false);
	let awaitingAudio = $state(false);
	let awaitTimer: ReturnType<typeof setTimeout> | undefined;
	let lastTrackId: string | null = null;
	let refreshing = false;
	let presenceRefreshing = false;
	let disposed = false;
	let unlistenEvents: (() => void) | null = null;
	let viewportHeight = $state(typeof window !== 'undefined' ? window.innerHeight : 1080);
	let waveformPeaks = $state<number[]>([]);
	let waveformTrackId = $state<string | null>(null);
	let waveformReady = $state(false);
	let waveformStatus = $state('idle');
	let waveformBusy = false;
	let cursorIdle = $state(false);
	let isFullscreen = $state(false);
	let cursorTimer: ReturnType<typeof setTimeout> | undefined;

	const partyName = $derived(snapshot?.party_name?.trim() || 'Party Player');
	const current = $derived(snapshot?.current_playback ?? null);
	const proposals = $derived(snapshot?.pending_proposals ?? []);
	const members = $derived(snapshot?.members ?? []);
	const skip = $derived(snapshot?.skip ?? null);
	const guestInfo = $derived(runtime?.guest_running ? runtime.info : null);
	const publicUrl = $derived(
		runtime?.public_invite_url ?? publicInviteUrl(runtime?.info, runtime?.tunnel)
	);
	const kioskQrSvg = $derived(
		publicUrl ? (runtime?.public_qr_svg ?? guestInfo?.qr_svg ?? '') : (guestInfo?.qr_svg ?? '')
	);
	const kioskInviteUrl = $derived(publicUrl ?? guestInfo?.invite_url ?? '');
	const localBaseUrl = $derived(guestInfo?.local_url ?? runtime?.info?.local_url ?? '');
	// Keep the big-screen layout on a single page: fewer queue rows on short displays.
	const queueLimit = $derived(
		viewportHeight >= 1000 ? 7 : viewportHeight >= 860 ? 5 : viewportHeight >= 740 ? 3 : 2
	);
	const visibleProposals = $derived(proposals.slice(0, queueLimit));

	const activeWaveformPeaks = $derived(
		current && waveformTrackId === current.playback_id ? waveformPeaks : []
	);
	const activeWaveformHasPeaks = $derived(
		activeWaveformPeaks.some((value) => Number.isFinite(value) && value > 0)
	);
	const waveformLoading = $derived.by(
		() =>
			Boolean(current) && waveformTrackId === current?.playback_id && waveformStatus === 'loading'
	);
	const waveformUnavailable = $derived.by(
		() =>
			Boolean(current) &&
			waveformTrackId === current?.playback_id &&
			!waveformLoading &&
			!activeWaveformHasPeaks
	);
	const onlineGuests = $derived((presence ?? []).filter((guest) => guest.online));
	const onlineCount = $derived(presence !== null ? onlineGuests.length + 1 : members.length);

	const clock = $derived(now.toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' }));
	const dateLabel = $derived(
		now.toLocaleDateString('en-GB', { weekday: 'long', day: 'numeric', month: 'long' })
	);

	const audioState = $derived.by<AudioState>(() => {
		if (!current) return 'idle';
		if (playback?.playing) return playback.paused ? 'paused' : 'playing';
		if (playback?.preparing || awaitingAudio) return 'loading';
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

	const durationSecs = $derived(
		typeof playback?.duration_secs === 'number' && playback.duration_secs > 0
			? playback.duration_secs
			: null
	);
	const progressPct = $derived(
		elapsed != null && durationSecs
			? Math.min(100, Math.max(0, (elapsed / durationSecs) * 100))
			: 0
	);
	const fallbackPct = $derived.by(() => {
		if (audioState === 'loading' && playback?.preparing && playback.prepare_progress != null) {
			return Math.min(100, Math.max(0, playback.prepare_progress * 100));
		}
		return progressPct;
	});

	const queueContext = $derived.by(() => {
		const round = snapshot?.current_round?.number ?? null;
		const nextName = proposals[0]?.display_name ?? null;
		if (round != null) {
			return nextName ? `Round ${round} · next: ${nextName}` : `Round ${round} · queue empty`;
		}
		if (nextName) return `Starting soon · next: ${nextName}`;
		return 'Waiting for the first track';
	});

	const showSkipPill = $derived(
		Boolean(
			current &&
				skip &&
				skip.playback_id === current.playback_id &&
				(skip.open || skip.outcome === 'passed' || skip.outcome === 'rejected')
		)
	);
	const skipThreshold = $derived(skip ? Math.floor(skip.eligible_voters / 2) + 1 : 0);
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

	$effect(() => {
		const id = current?.playback_id ?? null;
		if (!id) {
			awaitingAudio = false;
			lastTrackId = null;
			waveformTrackId = null;
			waveformPeaks = [];
			waveformReady = false;
			waveformStatus = 'idle';
			return;
		}
		if (id === lastTrackId) return;
		lastTrackId = id;
		waveformTrackId = id;
		waveformPeaks = [];
		waveformReady = false;
		waveformStatus = 'loading';
		queueMicrotask(() => void pollWaveform());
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
		const pollTimer = setInterval(() => void refreshAll(), 1500);
		const waveformTimer = setInterval(() => void pollWaveform(), 1000);
		const tickTimer = setInterval(() => {
			now = new Date();
			if (anchorRunning) clockNow = now.getTime();
		}, 500);
		const onResize = () => {
			viewportHeight = window.innerHeight;
		};
		const wakeCursor = () => {
			cursorIdle = false;
			if (cursorTimer) clearTimeout(cursorTimer);
			cursorTimer = setTimeout(() => {
				cursorIdle = true;
			}, 2600);
		};
		const onFullscreenChange = () => {
			isFullscreen = Boolean(document.fullscreenElement);
		};
		const cursorEvents = ['mousemove', 'mousedown', 'touchstart', 'keydown'] as const;
		for (const name of cursorEvents) {
			document.addEventListener(name, wakeCursor, { passive: true });
		}
		document.addEventListener('fullscreenchange', onFullscreenChange);
		wakeCursor();
		window.addEventListener('resize', onResize);
		return () => {
			disposed = true;
			clearInterval(pollTimer);
			clearInterval(waveformTimer);
			clearInterval(tickTimer);
			window.removeEventListener('resize', onResize);
			for (const name of cursorEvents) {
				document.removeEventListener(name, wakeCursor);
			}
			document.removeEventListener('fullscreenchange', onFullscreenChange);
			if (cursorTimer) clearTimeout(cursorTimer);
			if (awaitTimer) clearTimeout(awaitTimer);
			unlistenEvents?.();
			unlistenEvents = null;
		};
	});

	async function toggleFullscreen() {
		try {
			if (document.fullscreenElement) {
				await document.exitFullscreen();
			} else if (typeof document.documentElement.requestFullscreen === 'function') {
				await document.documentElement.requestFullscreen();
			}
		} catch {
			// Fullscreen may be denied by the window manager; the screen stays usable.
		}
	}

	async function connect() {
		try {
			const stop = await subscribePartyEvents({
				onState: (next) => {
					if (!disposed) {
						snapshot = next;
						connected = true;
					}
				},
				onPlayback: (next) => {
					if (!disposed) applyPlayback(next);
				},
				onRuntime: (next) => {
					if (!disposed) {
						runtime = next;
						connected = true;
					}
				},
				onWaveform: (next) => {
					if (disposed) return;
					const id = current?.playback_id ?? null;
					if (!id || (next.playback_id && next.playback_id !== id)) return;
					waveformTrackId = id;
					waveformPeaks = Array.isArray(next.peaks) ? next.peaks : [];
					waveformStatus = next.status ?? (next.ready ? 'ready' : 'loading');
					waveformReady = Boolean(next.ready) || waveformStatus === 'unavailable';
				}
			});
			if (disposed) {
				stop();
				return;
			}
			unlistenEvents = stop;
		} catch {
			// Event bridge unavailable — the poll below keeps the screen alive.
		}
		await refreshAll();
	}

	function applyPlayback(status: PlaybackStatus) {
		playback = status;
		anchorPos =
			typeof status.position_secs === 'number' && Number.isFinite(status.position_secs)
				? status.position_secs
				: null;
		anchorAt = Date.now();
		clockNow = anchorAt;
		anchorRunning = Boolean(status.playing && !status.paused);
		if (status.playing) awaitingAudio = false;
	}

	async function refreshAll() {
		if (refreshing || disposed) return;
		refreshing = true;
		void refreshPresence();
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
			connected = true;
		} catch {
			if (!disposed) connected = false;
		} finally {
			refreshing = false;
		}
	}

	async function refreshPresence() {
		if (presenceRefreshing || disposed) return;
		presenceRefreshing = true;
		try {
			const next = await getPresence();
			if (!disposed) presence = next;
		} catch {
			if (!disposed) presence = null;
		} finally {
			presenceRefreshing = false;
		}
	}

	async function pollWaveform() {
		if (disposed || waveformBusy) return;
		const id = current?.playback_id ?? null;
		if (!id) {
			if (waveformTrackId !== null || waveformPeaks.length > 0 || waveformReady) {
				waveformTrackId = null;
				waveformPeaks = [];
				waveformReady = false;
				waveformStatus = 'idle';
			}
			return;
		}
		if (waveformTrackId !== id) {
			waveformTrackId = id;
			waveformPeaks = [];
			waveformReady = false;
			waveformStatus = 'loading';
		}
		if (waveformReady) return;
		waveformBusy = true;
		try {
			const next = await getCurrentWaveform();
			if (disposed || current?.playback_id !== id) return;
			if (next.playback_id && next.playback_id !== id) return;
			waveformPeaks = Array.isArray(next.peaks) ? next.peaks : [];
			waveformStatus = next.status ?? (next.ready ? 'ready' : 'loading');
			waveformReady = Boolean(next.ready) || waveformStatus === 'unavailable';
		} catch {
			// Waveform extraction may still be running; the next poll retries.
		} finally {
			waveformBusy = false;
		}
	}
</script>

<svelte:head>
	<title
		>{snapshot?.party_name
			? `${snapshot.party_name} · Party screen`
			: 'Party screen · Party Player'}</title
	>
	<meta
		name="description"
		content="Party Player big-screen display — now playing, up next and how to join from your phone."
	/>
</svelte:head>

<div class="relative min-h-screen overflow-hidden {cursorIdle ? 'cursor-none' : ''}">
	<div
		class="relative flex min-h-screen flex-col px-5 py-5 sm:px-10 lg:px-14 lg:py-8 xl:px-16 xl:py-10"
	>
		<!-- Header -->
		<header class="flex flex-wrap items-center justify-between gap-x-6 gap-y-3">
			<div class="flex min-w-0 items-center gap-4">
				<div class="brand-mark h-12 w-12 rounded-[18px] lg:h-14 lg:w-14 lg:rounded-[20px]">
					<Disc3 class="h-6 w-6 lg:h-7 lg:w-7" strokeWidth={2.1} />
				</div>
				<div class="min-w-0 leading-tight">
					<p
						class="text-[11px] font-bold tracking-[0.24em] text-fuchsia-200/70 uppercase lg:text-xs"
					>
						Party screen
					</p>
					<h1
						class="mt-1 truncate text-2xl font-extrabold tracking-tight text-white sm:text-3xl xl:text-4xl"
					>
						{partyName}
					</h1>
				</div>
			</div>

			<div class="flex flex-wrap items-center gap-2.5 lg:gap-3.5">
				{#if runtime && !runtime.active}
					<span
						class="inline-flex h-10 items-center gap-2 rounded-full border border-amber-300/25 bg-amber-400/10 px-4 text-sm font-semibold text-amber-100"
					>
						<span class="h-2 w-2 rounded-full bg-amber-300"></span>
						Party paused
					</span>
				{:else if connected}
					<span
						class="inline-flex h-10 items-center gap-2 rounded-full border border-emerald-400/25 bg-emerald-500/10 px-4 text-sm font-semibold text-emerald-100"
					>
						<span class="live-dot h-2 w-2 rounded-full bg-emerald-400"></span>
						Live
					</span>
				{:else}
					<span
						class="inline-flex h-10 items-center gap-2 rounded-full border border-amber-300/25 bg-amber-400/10 px-4 text-sm font-semibold text-amber-100"
					>
						<LoaderCircle class="h-4 w-4 animate-spin" />
						Reconnecting…
					</span>
				{/if}

				{#if runtime?.tunnel?.active}
					<span
						class="hidden h-10 items-center gap-2 rounded-full border border-sky-400/25 bg-sky-500/10 px-4 text-sm font-semibold text-sky-100 sm:inline-flex"
					>
						<Globe class="h-4 w-4" />
						Internet
					</span>
				{:else if runtime}
					<span
						class="hidden h-10 items-center gap-2 rounded-full border border-white/[0.08] bg-white/[0.04] px-4 text-sm font-semibold text-white/55 sm:inline-flex"
					>
						<Wifi class="h-4 w-4" />
						Local
					</span>
				{/if}

				<button
					type="button"
					class="inline-flex h-10 items-center gap-2 rounded-full border border-white/[0.08] bg-white/[0.04] px-4 text-sm font-semibold text-white/65 transition hover:bg-white/[0.09] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
					onclick={() => void toggleFullscreen()}
					title="Toggle fullscreen"
					aria-label={isFullscreen ? 'Exit fullscreen' : 'Enter fullscreen'}
				>
					<Maximize2 class="h-4 w-4" />
					<span class="hidden sm:inline">{isFullscreen ? 'Exit fullscreen' : 'Fullscreen'}</span>
				</button>

				<div
					class="flex items-center gap-2.5 rounded-full border border-white/[0.08] bg-white/[0.04] py-1.5 pr-5 pl-4"
					aria-label="Local time"
				>
					<Clock class="h-4 w-4 text-white/45" />
					<span
						class="font-mono text-xl font-bold tracking-tight text-white tabular-nums sm:text-2xl xl:text-3xl"
					>
						{clock}
					</span>
				</div>
			</div>
		</header>

		<main
			class="mt-5 grid min-h-0 flex-1 grid-cols-1 items-stretch gap-5 lg:mt-7 lg:grid-cols-[minmax(0,1.68fr)_minmax(330px,1fr)] lg:gap-6 xl:gap-8"
		>
			<!-- HERO -->
			<section
				aria-label="Now playing"
				class="panel isolate flex min-h-[440px] min-w-0 flex-col overflow-hidden rounded-[36px] p-6 sm:p-8 xl:p-10 2xl:p-12"
			>
				{#if current}
					<NowPlayingBackdrop
						baseUrl={localBaseUrl}
						provider={current.provider}
						sourceId={current.source_id}
						label={current.title}
					/>
				{/if}
				<div class="relative z-10 flex flex-wrap items-center justify-between gap-2.5">
					<div class="flex flex-wrap items-center gap-2">
						<span
							class="inline-flex h-9 items-center gap-2 rounded-full border border-fuchsia-300/20 bg-fuchsia-500/10 px-3.5 text-[11px] font-bold tracking-[0.18em] text-fuchsia-100 uppercase lg:text-xs"
						>
							<Radio class="h-4 w-4" />
							Now playing
						</span>
						{#if current}
							<span
								class="inline-flex h-9 items-center rounded-full border border-white/[0.08] bg-white/[0.04] px-3.5 text-sm font-semibold text-white/60"
							>
								Round {current.round}
							</span>
							<span
								class="inline-flex h-9 items-center rounded-full border border-white/[0.08] bg-white/[0.04] px-3.5 text-sm font-semibold text-white/60"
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
							class="inline-flex flex-wrap items-center gap-x-2 gap-y-0.5 rounded-full border px-3 py-1.5 text-xs font-semibold {skipTone ===
							'passed'
								? 'border-emerald-400/25 bg-emerald-500/10 text-emerald-100'
								: skipTone === 'rejected'
									? 'border-rose-400/25 bg-rose-500/10 text-rose-100'
									: 'border-violet-300/25 bg-violet-500/10 text-violet-100'}"
							title="{skip.yes_votes} yes · {skip.no_votes} no · {skip.votes_cast} of {skip.eligible_voters} voted · {skipThreshold} yes needed"
						>
							<Vote class="h-3.5 w-3.5 shrink-0" />
							<span>{skipLabel}</span>
							<span class="text-white/35">·</span>
							<span class="tabular-nums">{skip.yes_votes}/{skipThreshold} yes</span>
							<span class="text-white/35">·</span>
							<span class="tabular-nums">{skip.votes_cast}/{skip.eligible_voters} voted</span>
						</div>
					{/if}
				</div>

				{#if current}
					<div
						class="relative z-10 mt-6 flex flex-1 flex-col items-center gap-6 sm:flex-row sm:items-center sm:gap-8 xl:mt-8 xl:gap-10 2xl:gap-12"
					>
						<TrackThumb
							baseUrl={localBaseUrl}
							provider={current.provider}
							sourceId={current.source_id}
							label={current.title}
							eager={true}
							class="aspect-square w-44 rounded-[32px] text-4xl shadow-[0_36px_72px_-32px_rgba(0,0,0,0.92)] ring-1 ring-white/15 sm:w-52 lg:w-64 xl:w-72 xl:rounded-[40px] 2xl:w-80"
						/>

						<!-- Track -->
						<div class="min-w-0 w-full flex-1 text-center sm:text-left">
							<h2
								class="line-clamp-4 text-[clamp(2.1rem,4.2vw,5.4rem)] leading-[0.98] font-black tracking-[-0.04em] text-balance [overflow-wrap:anywhere] text-white"
								title={current.title}
							>
								{current.title}
							</h2>
							<div
								class="mt-4 flex flex-wrap items-center justify-center gap-3 text-base text-white/55 sm:justify-start lg:mt-5 lg:text-lg xl:text-xl"
							>
								<Avatar name={current.display_name ?? current.participant ?? 'Guest'} size="lg" />
								<span>
									Proposed by
									<span class="font-semibold text-white/90">
										{current.display_name ?? 'a guest'}
									</span>
								</span>
							</div>

							<!-- Waveform / progress -->
							<div class="mt-6 lg:mt-7">
								{#if waveformLoading || activeWaveformHasPeaks}
									<Waveform
										peaks={activeWaveformHasPeaks ? activeWaveformPeaks : []}
										progress={progressPct}
										loading={waveformLoading}
										size="lg"
										label={waveformLoading ? 'Analyzing waveform' : 'Track waveform'}
									/>
								{:else}
									<div class="flex h-16 items-center">
										<div
											class="relative h-2 w-full overflow-hidden rounded-full bg-white/[0.09]"
											role="progressbar"
											aria-label="Track progress"
											aria-valuemin={0}
											aria-valuemax={100}
											aria-valuenow={Math.round(fallbackPct)}
											aria-valuetext={elapsed != null
												? `${formatDuration(elapsed)} ${durationSecs ? `of ${formatDuration(durationSecs)}` : 'elapsed'}`
												: 'Elapsed time unavailable'}
										>
											<div
												class="bg-accent-gradient absolute inset-y-0 left-0 rounded-full transition-[width] duration-200"
												style="width: {fallbackPct}%"
											></div>
										</div>
									</div>
								{/if}
								<div class="mt-2.5 flex flex-wrap items-center justify-between gap-x-4 gap-y-1.5">
									<span
										class="font-mono text-lg font-bold text-white/85 tabular-nums lg:text-xl xl:text-2xl"
									>
										{elapsed != null ? formatDuration(elapsed) : '0:00'}
										<span class="text-white/35">/</span>
										{durationSecs ? formatDuration(durationSecs) : '—'}
									</span>
									<span
										class="inline-flex items-center gap-2 text-sm font-semibold lg:text-base {audioState ===
										'playing'
											? 'text-emerald-200'
											: audioState === 'paused'
												? 'text-amber-200'
												: audioState === 'loading'
													? 'text-fuchsia-200'
													: 'text-white/40'}"
										title={waveformUnavailable ? 'Waveform unavailable — showing linear progress' : undefined}
									>
										{#if audioState === 'playing'}
											<span class="flex h-3.5 items-end gap-[3px]" aria-hidden="true">
												<span class="h-full w-[3px] rounded-full bg-emerald-300"></span>
												<span class="h-2/3 w-[3px] rounded-full bg-emerald-300"></span>
												<span class="h-4/5 w-[3px] rounded-full bg-emerald-300"></span>
											</span>
											Playing
										{:else if audioState === 'paused'}
											<span class="h-2 w-2 rounded-full bg-amber-300"></span>
											Paused
										{:else if audioState === 'loading'}
											<LoaderCircle class="h-4 w-4 animate-spin" />
											{preparingLabel}
										{:else}
											<span class="h-2 w-2 rounded-full bg-white/25"></span>
											Audio idle
										{/if}
									</span>
								</div>
							</div>
						</div>
					</div>
				{:else}
					<!-- Empty hero states -->
					<div class="relative z-10 flex flex-1 flex-col items-center justify-center px-2 py-10 text-center">
						{#if runtime && !runtime.active}
							<div
								class="flex h-24 w-24 items-center justify-center rounded-[32px] border border-white/10 bg-white/[0.05] text-white/70"
							>
								<Power class="h-10 w-10" />
							</div>
							<p class="{EYEBROW} mt-6 lg:text-xs">Party paused</p>
							<h2
								class="mt-3 max-w-2xl text-4xl leading-[1.02] font-black tracking-[-0.03em] text-balance text-white sm:text-5xl xl:text-6xl"
							>
								The music will be back shortly
							</h2>
							<p class="mt-4 max-w-md text-base leading-relaxed text-white/55 lg:text-lg">
								The host is taking a quick break. Stay tuned!
							</p>
						{:else if proposals.length > 0}
							<div
								class="flex h-24 w-24 items-center justify-center rounded-[32px] border border-white/10 bg-white/[0.05]"
							>
								<LoaderCircle class="h-10 w-10 animate-spin text-fuchsia-200" />
							</div>
							<p class="{EYEBROW} mt-6 lg:text-xs">Smart mix</p>
							<h2
								class="mt-3 max-w-2xl text-4xl leading-[1.02] font-black tracking-[-0.03em] text-balance text-white sm:text-5xl xl:text-6xl"
							>
								Cueing up the next track…
							</h2>
							<p class="mt-4 max-w-lg text-base leading-relaxed text-white/55 lg:text-lg">
								<span class="font-semibold text-white/85">{proposals[0].title}</span> by
								{proposals[0].display_name} starts automatically.
							</p>
						{:else}
							<div
								class="flex h-24 w-24 items-center justify-center rounded-[32px] border border-white/10 bg-white/[0.05] text-white/85 shadow-2xl"
							>
								<QrCode class="h-12 w-12" />
							</div>
							<p class="{EYEBROW} mt-6 lg:text-xs">Waiting for the first track</p>
							<h2
								class="mt-3 max-w-3xl text-4xl leading-[1.02] font-black tracking-[-0.03em] text-balance text-white sm:text-5xl xl:text-6xl"
							>
								Scan the QR to drop the first song
							</h2>
							<p class="mt-4 max-w-lg text-base leading-relaxed text-white/55 lg:text-lg">
								Guests join from their phone and queue a track. Playback starts all by itself.
							</p>
						{/if}
					</div>
				{/if}

				<!-- Footer: room presence + queue -->
				<div
					class="relative z-10 mt-6 flex flex-wrap items-center justify-between gap-x-6 gap-y-2 border-t border-white/[0.07] pt-4 lg:mt-8"
				>
					<div class="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-white/45">
						<span>{dateLabel}</span>
						<span class="inline-flex items-center gap-1.5">
							<ListMusic class="h-3.5 w-3.5 text-sky-200/75" />
							{proposals.length} queued
						</span>
					</div>

					<div class="flex flex-wrap items-center gap-x-3 gap-y-2 text-sm">
						{#if onlineGuests.length > 0}
							<div class="flex items-center -space-x-1.5" aria-hidden="true">
								{#each onlineGuests.slice(0, 4) as guest (guest.participant)}
									<Avatar name={guest.display_name} size="xs" class="ring-2 ring-[#0b0912]" />
								{/each}
								{#if onlineGuests.length > 4}
									<span
										class="inline-flex h-5 items-center justify-center rounded-full bg-white/10 px-1.5 text-[9px] font-bold text-white/70 ring-2 ring-[#0b0912]"
									>
										+{onlineGuests.length - 4}
									</span>
								{/if}
							</div>
						{/if}
						<span class="inline-flex items-center gap-1.5 text-white/55">
							<span class="h-2 w-2 rounded-full bg-emerald-400"></span>
							<span class="font-semibold text-white/85 tabular-nums">{onlineCount}</span>
							online
						</span>
						<span class="inline-flex items-center gap-1.5 text-white/45">
							<Users class="h-4 w-4 text-violet-200/75" />
							<span class="tabular-nums">{members.length}</span>
							{members.length === 1 ? 'member' : 'members'}
						</span>
					</div>
				</div>
			</section>

			<!-- SIDE -->
			<div class="flex min-h-0 min-w-0 flex-col gap-5 lg:gap-6">
				<!-- UP NEXT -->
				<section
					aria-label="Up next"
					class="panel flex min-h-[220px] min-w-0 flex-1 flex-col rounded-[32px] p-4 sm:p-5 2xl:p-6"
				>
					<div class="flex items-start justify-between gap-3">
						<div class="flex min-w-0 items-center gap-3">
							<span
								class="flex h-10 w-10 shrink-0 items-center justify-center rounded-2xl border border-white/[0.07] bg-white/[0.05] text-sky-200"
							>
								<ListMusic class="h-5 w-5" />
							</span>
							<div class="min-w-0">
								<h2 class="text-xl font-extrabold tracking-tight text-white">Up next</h2>
								<p class="mt-0.5 truncate text-[13px] text-white/50">{queueContext}</p>
							</div>
						</div>
						<span
							class="inline-flex h-8 shrink-0 items-center rounded-full border border-white/[0.08] bg-white/[0.04] px-3 text-xs font-semibold text-white/60"
						>
							{proposals.length} in queue
						</span>
					</div>

					{#if proposals.length === 0}
						<div
							class="mt-4 flex flex-1 flex-col items-center justify-center rounded-2xl border border-dashed border-white/10 px-4 py-8 text-center"
						>
							<span
								class="flex h-11 w-11 items-center justify-center rounded-2xl bg-white/[0.04] text-white/35"
							>
								<ListMusic class="h-5 w-5" />
							</span>
							<p class="mt-3 text-sm font-semibold text-white/80">The queue is empty</p>
							<p class="mt-1 max-w-xs text-xs leading-relaxed text-white/45">
								Scan the QR code to add the next song.
							</p>
						</div>
					{:else}
						<ol class="mt-4 min-h-0 flex-1 space-y-2 overflow-y-auto pr-0.5">
							{#each visibleProposals as proposal, index (proposal.proposal_id)}
								<li
									class="flex items-center gap-3 rounded-2xl border border-white/[0.04] bg-white/[0.035] px-2.5 py-2"
								>
									<span
										class="w-6 shrink-0 text-center font-mono text-xs font-bold {index === 0
											? 'text-fuchsia-200'
											: 'text-white/40'}"
									>
										{String(index + 1).padStart(2, '0')}
									</span>
									<TrackThumb
										baseUrl={localBaseUrl}
										provider={proposal.provider}
										sourceId={proposal.source_id}
										label={proposal.title}
										class="h-12 w-12 rounded-xl text-sm ring-1 ring-white/10"
									/>
									<div class="min-w-0 flex-1">
										<p
											class="truncate text-sm font-semibold text-white/95"
											title={proposal.title}
										>
											{proposal.title}
										</p>
										<div
											class="mt-1 flex min-w-0 flex-wrap items-center gap-x-2 gap-y-0.5 text-xs text-white/45"
										>
											<span class="truncate">{proposal.display_name}</span>
											{#if index === 0}
												<span
													class="inline-flex shrink-0 items-center gap-1 font-semibold text-fuchsia-200/90"
												>
													<span class="h-1 w-1 rounded-full bg-fuchsia-300"></span>
													up next
												</span>
											{/if}
											{#if proposal.played_count}
												<span
													class="shrink-0 rounded-full bg-white/[0.06] px-1.5 py-0.5 text-[10px] font-semibold text-white/50 tabular-nums"
												>
													played {proposal.played_count}×
												</span>
											{/if}
										</div>
									</div>
								</li>
							{/each}
						</ol>
						{#if proposals.length > queueLimit}
							<p class="mt-2 shrink-0 text-center text-xs text-white/40">
								+ {proposals.length - queueLimit} more in the queue
							</p>
						{/if}
					{/if}
				</section>

				<!-- JOIN -->
				<section
					aria-label="Join the party"
					class="panel min-w-0 rounded-[32px] p-4 sm:p-5 2xl:p-6"
				>
					{#if guestInfo}
						<div class="flex items-center gap-4 sm:gap-5 xl:gap-4 2xl:gap-5">
							<div class="w-28 shrink-0 sm:w-32 lg:w-28 xl:w-36 2xl:w-44">
								<div class="qr-frame rounded-[22px] bg-white p-2.5 shadow-xl ring-1 ring-white/20">
									{@html kioskQrSvg}
								</div>
							</div>
							<div class="min-w-0 flex-1">
								<p class={EYEBROW}>Invite</p>
								<h2
									class="mt-1 text-lg font-extrabold tracking-tight text-white xl:text-xl 2xl:text-2xl"
								>
									Scan to join
								</h2>
								<p class="mt-1 text-[13px] leading-snug text-white/50 2xl:text-sm">
									Search YouTube and queue a song — no app needed.
								</p>
								<p
									class="mt-2 truncate font-mono text-[12px] text-white/70 2xl:text-[13px]"
									title={kioskInviteUrl}
								>
									{publicUrl ? publicUrl : guestInfo.base_url}
								</p>
								{#if guestInfo.mdns_host}
									<p class="mt-0.5 truncate text-xs text-white/40">or {guestInfo.mdns_host}</p>
								{/if}
								{#if publicUrl}
									<p class="mt-2 flex items-start gap-1.5 text-xs leading-snug text-sky-200/75">
										<Globe class="mt-0.5 h-3.5 w-3.5 shrink-0" />
										<span>Public invite active — works outside this network</span>
									</p>
								{:else if runtime?.tunnel?.active}
									<p class="mt-2 flex items-start gap-1.5 text-xs leading-snug text-sky-200/75">
										<Globe class="mt-0.5 h-3.5 w-3.5 shrink-0" />
										<span>Also online — ask the host for the public link</span>
									</p>
								{/if}
							</div>
						</div>
					{:else if runtime?.active}
						<div class="flex items-center gap-4 sm:gap-5 xl:gap-4 2xl:gap-5">
							<div
								class="skeleton flex aspect-square w-28 shrink-0 items-center justify-center rounded-[22px] sm:w-32 lg:w-28 xl:w-36 2xl:w-44"
							>
								<LoaderCircle class="h-7 w-7 animate-spin text-fuchsia-200" />
							</div>
							<div class="min-w-0 flex-1">
								<p class={EYEBROW}>Invite</p>
								<h2
									class="mt-1 text-lg font-extrabold tracking-tight text-white xl:text-xl 2xl:text-2xl"
								>
									Opening the invite…
								</h2>
								<p class="mt-1 text-[13px] leading-snug text-white/50 2xl:text-sm">
									The QR code appears here in a moment.
								</p>
							</div>
						</div>
					{:else}
						<div class="flex items-center gap-4 sm:gap-5 xl:gap-4 2xl:gap-5">
							<div
								class="flex aspect-square w-28 shrink-0 items-center justify-center rounded-[22px] border border-white/10 bg-white/[0.04] text-white/30 sm:w-32 lg:w-28 xl:w-36 2xl:w-44"
							>
								<QrCode class="h-10 w-10" />
							</div>
							<div class="min-w-0 flex-1">
								<p class={EYEBROW}>Invite</p>
								<h2
									class="mt-1 text-lg font-extrabold tracking-tight text-white xl:text-xl 2xl:text-2xl"
								>
									The invite opens with the party
								</h2>
								<p class="mt-1 text-[13px] leading-snug text-white/50 2xl:text-sm">
									Hang tight — the music and the QR code will be back in a moment.
								</p>
							</div>
						</div>
					{/if}
				</section>
			</div>
		</main>
	</div>
</div>
