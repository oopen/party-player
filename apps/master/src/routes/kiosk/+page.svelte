<script lang="ts">
	import { onMount } from 'svelte';
	import {
		Clock,
		Disc3,
		Globe,
		ListMusic,
		LoaderCircle,
		Power,
		QrCode,
		Radio,
		Users,
		Vote,
		Wifi
	} from '@lucide/svelte';
	import {
		formatDuration,
		getPlaybackStatus,
		publicInviteUrl,
		getRuntimeStatus,
		getSnapshot,
		subscribePartyEvents,
		type PartySnapshot,
		type PlaybackStatus,
		type RuntimeStatus
	} from '../../lib/api';
	import { EYEBROW, artworkGradient, initials } from '../../lib/ui';
	import Avatar from '../../lib/components/Avatar.svelte';

	type AudioState = 'playing' | 'paused' | 'loading' | 'idle';

	let snapshot = $state<PartySnapshot | null>(null);
	let runtime = $state<RuntimeStatus | null>(null);
	let playback = $state<PlaybackStatus | null>(null);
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
	let disposed = false;
	let unlistenEvents: (() => void) | null = null;
	let viewportHeight = $state(typeof window !== 'undefined' ? window.innerHeight : 1080);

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
	const currentThumb = $derived(
		current && localBaseUrl
			? `${localBaseUrl.replace(/\/+$/, '')}/api/thumbnail/${encodeURIComponent(current.provider)}/${encodeURIComponent(current.source_id)}`
			: null
	);
	// Keep the big-screen layout on a single page: fewer queue rows on short displays.
	const queueLimit = $derived(
		viewportHeight >= 1000 ? 7 : viewportHeight >= 860 ? 5 : viewportHeight >= 740 ? 3 : 2
	);
	const visibleProposals = $derived(proposals.slice(0, queueLimit));

	const nameById = $derived(
		new Map(members.map((member) => [member.participant, member.display_name]))
	);
	const roundOrder = $derived(
		(snapshot?.current_round?.eligible_order ?? []).map((id) => ({
			id,
			name: nameById.get(id) ?? 'Guest'
		}))
	);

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
		Boolean(skip && (skip.open || skip.outcome === 'passed' || skip.outcome === 'rejected'))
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
		const pollTimer = setInterval(() => void refreshAll(), 1500);
		const tickTimer = setInterval(() => {
			now = new Date();
			if (anchorRunning) clockNow = now.getTime();
		}, 500);
		const onResize = () => {
			viewportHeight = window.innerHeight;
		};
		window.addEventListener('resize', onResize);
		return () => {
			disposed = true;
			clearInterval(pollTimer);
			clearInterval(tickTimer);
			window.removeEventListener('resize', onResize);
			if (awaitTimer) clearTimeout(awaitTimer);
			unlistenEvents?.();
			unlistenEvents = null;
		};
	});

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

<div class="relative min-h-screen overflow-hidden">
	<div
		class="pointer-events-none fixed -top-48 -left-32 h-[620px] w-[820px] rounded-full bg-violet-600/[0.18] hidden"
	></div>
	<div
		class="pointer-events-none fixed top-1/4 -right-40 h-[560px] w-[680px] rounded-full bg-fuchsia-500/[0.12] hidden"
	></div>
	<div
		class="pointer-events-none fixed -bottom-56 left-1/3 h-[520px] w-[760px] rounded-full bg-orange-500/[0.08] hidden"
	></div>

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
			class="mt-6 grid min-h-0 flex-1 grid-cols-1 items-stretch gap-5 lg:mt-8 lg:grid-cols-[minmax(0,1.62fr)_minmax(340px,1fr)] lg:gap-6 xl:gap-8"
		>
			<!-- HERO -->
			<section
				aria-label="Now playing"
				class="panel isolate flex min-h-[440px] flex-col overflow-hidden rounded-[36px] p-6 sm:p-8 xl:p-10 2xl:p-12"
			>
				<div
					class="pointer-events-none absolute -top-52 -right-36 -z-10 h-[560px] w-[560px] rounded-full bg-fuchsia-500/[0.15] hidden"
				></div>
				<div
					class="pointer-events-none absolute -bottom-60 -left-32 -z-10 h-[520px] w-[520px] rounded-full bg-violet-600/[0.18] hidden"
				></div>

				<div class="flex flex-wrap items-center justify-between gap-2.5">
					<div class="flex flex-wrap items-center gap-2.5">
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
							class="flex items-center gap-2 rounded-full border px-3.5 py-2 text-sm font-semibold {skipTone ===
							'passed'
								? 'border-emerald-400/25 bg-emerald-500/10 text-emerald-100'
								: skipTone === 'rejected'
									? 'border-rose-400/25 bg-rose-500/10 text-rose-100'
									: 'border-violet-300/25 bg-violet-500/10 text-violet-100'}"
							title="{skip.yes_votes} yes · {skip.no_votes} no · {skip.votes_cast} of {skip.eligible_voters} voted"
						>
							<Vote class="h-4 w-4" />
							<span>{skipLabel}</span>
							<span class="text-white/35">·</span>
							<span class="tabular-nums">{skip.yes_votes}/{skip.eligible_voters} yes</span>
						</div>
					{/if}
				</div>

				{#if current}
					<div
						class="mt-7 flex flex-1 flex-col justify-center gap-8 sm:flex-row sm:items-center sm:gap-9 xl:gap-12"
					>
						<!-- Artwork -->
						<div
							class="relative mx-auto w-36 shrink-0 sm:mx-0 sm:w-44 lg:w-48 xl:w-60 2xl:w-72"
							aria-hidden="true"
						>
							<div
								class="pointer-events-none absolute -inset-5 -z-10 rounded-[48px] opacity-75 hidden"
								style="background-image: {artworkGradient(current.participant || current.title)}"
							></div>
							<div
								class="relative aspect-square overflow-hidden rounded-[34px] shadow-[0_40px_80px_-30px_rgba(0,0,0,0.9)] ring-1 ring-white/15 xl:rounded-[42px]"
								style="background-image: {artworkGradient(current.participant || current.title)}"
							>
								<div
									class="absolute inset-0 bg-[radial-gradient(120%_90%_at_18%_10%,rgba(255,255,255,0.38),transparent_55%)]"
								></div>
								<div
									class="absolute inset-0 bg-[radial-gradient(90%_70%_at_85%_95%,rgba(0,0,0,0.35),transparent_60%)]"
								></div>
								<span
									class="absolute inset-0 flex items-center justify-center text-[5rem] leading-none font-black tracking-tighter text-white/95 uppercase drop-shadow-[0_8px_24px_rgba(0,0,0,0.35)] select-none xl:text-[8rem]"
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
										class="absolute right-5 bottom-5 flex h-9 items-end gap-1.5"
										aria-hidden="true"
									>
										{#each [0, 1, 2, 3, 4] as bar (bar)}
											<span
												class="eq-bar h-full w-1.5 rounded-full bg-white/90"
												style="animation-delay: {bar * 0.14}s"
											></span>
										{/each}
									</div>
								{:else}
									<div
										class="absolute right-5 bottom-5 flex h-9 w-9 items-center justify-center rounded-full bg-black/25 text-white/80"
									>
										<Disc3 class="h-5 w-5 {audioState === 'loading' ? 'spin-slow' : ''}" />
									</div>
								{/if}
							</div>
						</div>

						<!-- Track -->
						<div class="min-w-0 flex-1">
							<h2
								class="line-clamp-4 text-[clamp(2.4rem,4.5vw,5.6rem)] leading-[0.98] font-black tracking-[-0.04em] text-balance [overflow-wrap:anywhere] text-white"
								title={current.title}
							>
								{current.title}
							</h2>
							<div
								class="mt-5 flex flex-wrap items-center gap-3 text-base text-white/55 lg:text-xl"
							>
								<Avatar name={current.display_name ?? current.participant ?? 'Guest'} size="lg" />
								<span>
									Proposed by
									<span class="font-semibold text-white/90">
										{current.display_name ?? 'a guest'}
									</span>
								</span>
							</div>

							<!-- Progress -->
							<div class="mt-8">
								<div
									class="relative h-2 overflow-hidden rounded-full bg-white/[0.09]"
									role="progressbar"
									aria-label="Track progress"
									aria-valuetext={elapsed != null
										? `${formatDuration(elapsed)} ${durationSecs ? `of ${formatDuration(durationSecs)}` : 'elapsed'}`
										: 'Elapsed time unavailable'}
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
								</div>
								<div class="mt-3 flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
									<span class="font-mono text-xl font-bold text-white/85 tabular-nums lg:text-2xl">
										{elapsed != null ? formatDuration(elapsed) : '0:00'} / {durationSecs
											? formatDuration(durationSecs)
											: '—'}
									</span>
									<span
										class="inline-flex items-center gap-2 text-base font-semibold lg:text-lg {audioState ===
										'playing'
											? 'text-emerald-200'
											: audioState === 'paused'
												? 'text-amber-200'
												: audioState === 'loading'
													? 'text-fuchsia-200'
													: 'text-white/40'}"
									>
										{#if audioState === 'playing'}
											<span class="flex h-4 items-end gap-[3px]" aria-hidden="true">
												<span class="eq-bar h-full w-[3px] rounded-full bg-emerald-300"></span>
												<span
													class="eq-bar h-full w-[3px] rounded-full bg-emerald-300"
													style="animation-delay: 0.18s"
												></span>
												<span
													class="eq-bar h-full w-[3px] rounded-full bg-emerald-300"
													style="animation-delay: 0.36s"
												></span>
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
					<div class="flex flex-1 flex-col items-center justify-center px-2 py-12 text-center">
						{#if runtime && !runtime.active}
							<div class="relative flex h-28 w-28 items-center justify-center">
								<div
									class="bg-accent-gradient absolute inset-0 rounded-[36px] opacity-25 hidden"
								></div>
								<div
									class="relative flex h-24 w-24 items-center justify-center rounded-[32px] border border-white/10 bg-white/[0.05] text-white/70"
								>
									<Power class="h-10 w-10" />
								</div>
							</div>
							<p class="{EYEBROW} mt-7 lg:text-xs">Party paused</p>
							<h2
								class="mt-3 max-w-2xl text-4xl leading-[1.02] font-black tracking-[-0.03em] text-balance text-white sm:text-5xl xl:text-6xl"
							>
								The music will be back shortly
							</h2>
							<p class="mt-4 max-w-md text-base leading-relaxed text-white/55 lg:text-lg">
								The host is taking a quick break. Stay tuned!
							</p>
						{:else if proposals.length > 0}
							<div class="relative flex h-28 w-28 items-center justify-center">
								<div class="absolute inset-0 rounded-full bg-fuchsia-500/25 hidden"></div>
								<div
									class="relative flex h-24 w-24 items-center justify-center rounded-full border border-white/10 bg-white/[0.05]"
								>
									<LoaderCircle class="h-10 w-10 animate-spin text-fuchsia-200" />
								</div>
							</div>
							<p class="{EYEBROW} mt-7 lg:text-xs">Smart mix</p>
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
							<div class="relative">
								<div
									class="bg-accent-gradient absolute -inset-8 -z-10 rounded-full opacity-30 hidden"
								></div>
								<div
									class="relative flex h-28 w-28 items-center justify-center rounded-[36px] border border-white/10 bg-white/[0.05] text-white/85 shadow-2xl"
								>
									<QrCode class="h-12 w-12" />
								</div>
							</div>
							<p class="{EYEBROW} mt-8 lg:text-xs">Waiting for the first track</p>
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

				<!-- Footer: round + stats -->
				<div
					class="mt-8 flex flex-wrap items-center justify-between gap-x-8 gap-y-3 border-t border-white/[0.07] pt-5"
				>
					{#if roundOrder.length > 0}
						<div class="flex flex-wrap items-center gap-2">
							<span class="mr-1 text-[11px] font-bold tracking-[0.18em] text-white/35 uppercase">
								Round order
							</span>
							{#each roundOrder.slice(0, 6) as entry, index (entry.id)}
								<span
									class="inline-flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-xs font-medium {entry.id ===
									current?.participant
										? 'border-fuchsia-300/40 bg-fuchsia-500/15 text-white'
										: 'border-white/[0.08] bg-white/[0.04] text-white/60'}"
								>
									<span class="font-mono text-[10px] text-fuchsia-200/80">{index + 1}</span>
									{entry.name}
								</span>
							{/each}
							{#if roundOrder.length > 6}
								<span class="text-xs text-white/35">+{roundOrder.length - 6}</span>
							{/if}
						</div>
					{:else}
						<span class="text-xs text-white/35">{dateLabel}</span>
					{/if}

					<div class="flex flex-wrap items-center gap-x-6 gap-y-2 text-sm text-white/50">
						<span class="inline-flex items-center gap-2">
							<Users class="h-4 w-4 text-violet-200/80" />
							{members.length}
							{members.length === 1 ? 'guest' : 'guests'} here
						</span>
						<span class="inline-flex items-center gap-2">
							<ListMusic class="h-4 w-4 text-sky-200/80" />
							{proposals.length} queued
						</span>
					</div>
				</div>
			</section>

			<!-- SIDE -->
			<div class="flex min-h-0 flex-col gap-5 lg:gap-6">
				<!-- UP NEXT -->
				<section
					aria-label="Up next"
					class="panel flex min-h-[220px] flex-1 flex-col rounded-[32px] p-5 sm:p-6 xl:p-5 2xl:p-7"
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
							class="mt-5 flex flex-1 flex-col items-center justify-center rounded-2xl border border-dashed border-white/10 px-4 py-8 text-center"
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
						<ol class="mt-5 space-y-2.5">
							{#each visibleProposals as proposal, index (proposal.proposal_id)}
								<li
									class="rise-in flex items-center gap-3.5 rounded-2xl border border-transparent bg-white/[0.035] px-3.5 py-3"
								>
									<span
										class="flex h-11 w-11 shrink-0 items-center justify-center rounded-xl font-mono text-sm font-bold {index ===
										0
											? 'bg-accent-gradient text-white shadow-[0_8px_20px_-8px_rgba(217,70,239,0.7)]'
											: 'bg-white/[0.05] text-white/45'}"
									>
										{String(index + 1).padStart(2, '0')}
									</span>
									<div class="min-w-0 flex-1">
										<p
											class="truncate text-base font-semibold text-white/95"
											title={proposal.title}
										>
											{proposal.title}
										</p>
										<div class="mt-1 flex items-center gap-2 text-xs text-white/45">
											<Avatar name={proposal.display_name} size="xs" />
											<span class="truncate">{proposal.display_name}</span>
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
						{#if proposals.length > queueLimit}
							<p class="mt-3 text-center text-xs text-white/40">
								+ {proposals.length - queueLimit} more in the queue
							</p>
						{/if}
					{/if}
				</section>

				<!-- JOIN -->
				<section
					aria-label="Join the party"
					class="panel rounded-[32px] p-5 sm:p-6 lg:p-5 xl:p-5 2xl:p-7"
				>
					{#if guestInfo}
						<div class="flex items-center gap-4 sm:gap-5 lg:gap-4 xl:gap-5 2xl:gap-6">
							<div class="relative w-28 shrink-0 sm:w-36 lg:w-28 xl:w-40 2xl:w-48">
								<div
									class="pointer-events-none absolute -inset-3 -z-10 rounded-[32px] bg-gradient-to-br from-violet-500/25 via-fuchsia-500/10 to-orange-400/20 hidden"
								></div>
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
								<p class="mt-1 text-[13px] leading-snug text-white/50 2xl:mt-1.5 2xl:text-sm">
									Search YouTube and queue a song — no app needed.
								</p>
								<p
									class="mt-2 truncate font-mono text-[12.5px] text-white/70 2xl:mt-3 2xl:text-[13px]"
									title={kioskInviteUrl}
								>
									{publicUrl ? publicUrl : guestInfo.base_url}
								</p>
								{#if guestInfo.mdns_host}
									<p class="mt-0.5 truncate text-xs text-white/40">or {guestInfo.mdns_host}</p>
								{/if}
								{#if runtime?.tunnel?.active}
									<p class="mt-2 flex items-start gap-1.5 text-xs leading-snug text-sky-200/75">
										<Globe class="mt-0.5 h-3.5 w-3.5 shrink-0" />
										<span>Also online — ask the host for the public link</span>
									</p>
								{/if}
							</div>
						</div>
					{:else if runtime?.active}
						<div class="flex items-center gap-4 sm:gap-5 lg:gap-4 xl:gap-5 2xl:gap-6">
							<div
								class="skeleton flex h-28 w-28 shrink-0 items-center justify-center rounded-[22px] sm:h-36 sm:w-36 lg:h-28 lg:w-28 xl:h-40 xl:w-40 2xl:h-48 2xl:w-48"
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
						<div class="flex items-center gap-4 sm:gap-5 lg:gap-4 xl:gap-5 2xl:gap-6">
							<div
								class="flex h-28 w-28 shrink-0 items-center justify-center rounded-[22px] border border-white/10 bg-white/[0.04] text-white/30 sm:h-36 sm:w-36 lg:h-28 lg:w-28 xl:h-40 xl:w-40 2xl:h-48 2xl:w-48"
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
