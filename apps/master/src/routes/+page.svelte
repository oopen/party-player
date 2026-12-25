<script lang="ts">
	import { onMount } from 'svelte';
	import {
		AlertCircle,
		Check,
		Copy,
		Disc3,
		Globe,
		ListMusic,
		Monitor,
		Music2,
		Play,
		QrCode,
		Radio,
		RefreshCw,
		RotateCcw,
		ScrollText,
		Search,
		ShieldAlert,
		SkipForward,
		Sparkles,
		Square,
		Timer,
		Users,
		UserPlus,
		Volume2,
		Vote,
		Wrench,
		X
	} from '@lucide/svelte';
	import {
		approveJoin,
		auditSummary,
		castVote,
		errorMessage,
		formatDuration,
		getAppInfo,
		getGuestServerStatus,
		getPlaybackStatus,
		getSnapshot,
		getToolchainStatus,
		hostSkipCurrent,
		nextTurn,
		openKioskWindow,
		openSkipMotion,
		playCurrent,
		queueYouTubeResult,
		rejectJoin,
		requestJoin,
		searchYouTube,
		startGuestServer,
		startNextRound,
		startTunnel,
		stopGuestServer,
		stopPlayback,
		stopTunnel,
		setJoinPolicy,
		submitProposal,
		type AppInfo,
		type GuestServerStatus,
		type JoinPolicy,
		type PartySnapshot,
		type PlaybackStatus,
		type SkipVoteChoice,
		type ToolchainStatus,
		type YouTubeSearchResult
	} from '../lib/api';
	import {
		BADGE,
		CARD,
		CARD_BODY,
		CARD_HEADER,
		INPUT,
		LABEL,
		buttonClass
	} from '../lib/ui';

	let snapshot = $state<PartySnapshot | null>(null);
	let toolchain = $state<ToolchainStatus | null>(null);
	let appInfo = $state<AppInfo | null>(null);
	let error = $state<string | null>(null);
	let busy = $state(false);
	let booted = $state(false);
	let joinName = $state('');
	let proposalParticipant = $state('');
	let proposalTitle = $state('');
	let elapsedSecs = $state(60);
	let ytQuery = $state('');
	let ytResults = $state<YouTubeSearchResult[]>([]);
	let ytSearching = $state(false);
	let ytSearchedQuery = $state('');
	let playback = $state<PlaybackStatus | null>(null);
	let audioBusy = $state(false);
	let guest = $state<GuestServerStatus | null>(null);
	let guestBusy = $state(false);
	let autoPlay = $state(true);
	let autoAdvancing = $state(false);
	let suppressAutoAdvance = false;

	const joinPolicies: { value: JoinPolicy; label: string; hint: string }[] = [
		{ value: 'open', label: 'Open', hint: 'Guests join instantly' },
		{ value: 'approval_required', label: 'Approval', hint: 'Host approves each guest' },
		{ value: 'closed', label: 'Closed', hint: 'No new guests' }
	];

	const members = $derived(snapshot?.members ?? []);
	const pendingJoins = $derived(snapshot?.pending_joins ?? []);
	const pendingProposals = $derived(snapshot?.pending_proposals ?? []);
	const auditEntries = $derived([...(snapshot?.audit ?? [])].reverse());
	const nameById = $derived(new Map(members.map((member) => [member.participant, member.display_name])));
	const roundActive = $derived(snapshot?.current_round != null);
	const current = $derived(snapshot?.current_playback ?? null);
	const skip = $derived(snapshot?.skip ?? null);
	const threshold = $derived(skip ? Math.floor(skip.eligible_voters / 2) + 1 : 0);
	const yesPct = $derived(
		skip && skip.eligible_voters > 0
			? Math.min(100, (skip.yes_votes / skip.eligible_voters) * 100)
			: 0
	);
	const roundOrderNames = $derived(
		(snapshot?.current_round?.eligible_order ?? []).map((id) => nameById.get(id) ?? id)
	);
	const publicInviteUrl = $derived.by(() => {
		const info = guest?.info;
		const tunnelUrl = guest?.tunnel.public_url;
		if (!info || !tunnelUrl) return null;
		const token = info.invite_url.includes('#') ? info.invite_url.split('#')[1] : '';
		return `${tunnelUrl}/join${token ? `#${token}` : ''}`;
	});

	$effect(() => {
		const list = snapshot?.members ?? [];
		if (!list.some((member) => member.participant === proposalParticipant)) {
			proposalParticipant = list[0]?.participant ?? '';
		}
	});

	onMount(() => {
		void bootstrap();
		const timer = setInterval(() => void pollPlayback(), 1200);
		return () => clearInterval(timer);
	});

	async function pollPlayback() {
		if (audioBusy || autoAdvancing) return;
		try {
			const status = await getPlaybackStatus();
			const wasPlaying = playback?.playing ?? false;
			playback = status;
			if (status.playing) {
				suppressAutoAdvance = false;
				return;
			}
			if (wasPlaying && autoPlay && !suppressAutoAdvance && !busy) {
				suppressAutoAdvance = true;
				await autoAdvance();
			}
		} catch {
			// Transient IPC/status error: retry on next tick.
		}
	}

	async function bootstrap() {
		try {
			const [snap, tc, info, audio, guestStatus] = await Promise.all([
				getSnapshot(),
				getToolchainStatus(),
				getAppInfo(),
				getPlaybackStatus(),
				getGuestServerStatus()
			]);
			snapshot = snap;
			toolchain = tc;
			appInfo = info;
			playback = audio;
			guest = guestStatus;
		} catch (err) {
			error = errorMessage(err);
		} finally {
			booted = true;
		}
	}

	async function copyText(value: string) {
		error = null;
		try {
			await navigator.clipboard.writeText(value);
		} catch {
			error = 'Clipboard unavailable — select and copy the link manually.';
		}
	}

	function copyInviteLink() {
		const url = guest?.info?.invite_url;
		if (url) void copyText(url);
	}

	async function startGuestAction() {
		if (guestBusy) return;
		guestBusy = true;
		error = null;
		try {
			guest = await startGuestServer();
		} catch (err) {
			error = errorMessage(err);
		} finally {
			guestBusy = false;
		}
	}

	async function stopGuestAction() {
		if (guestBusy) return;
		guestBusy = true;
		error = null;
		try {
			guest = await stopGuestServer();
		} catch (err) {
			error = errorMessage(err);
		} finally {
			guestBusy = false;
		}
	}

	async function startTunnelAction() {
		if (guestBusy || !guest?.running) return;
		const consent = window.confirm(
			'Expose the guest web page to the Internet through OpenTunnel?\n\n' +
				'Anyone with the invite link and token can reach the embedded server while the tunnel is active. ' +
				'The route is closed when you stop it or close the party.'
		);
		if (!consent) return;
		guestBusy = true;
		error = null;
		try {
			guest = await startTunnel();
		} catch (err) {
			error = errorMessage(err);
			try {
				guest = await getGuestServerStatus();
			} catch {
				// Keep the original tunnel error visible.
			}
		} finally {
			guestBusy = false;
		}
	}

	async function stopTunnelAction() {
		if (guestBusy) return;
		guestBusy = true;
		error = null;
		try {
			guest = await stopTunnel();
		} catch (err) {
			error = errorMessage(err);
		} finally {
			guestBusy = false;
		}
	}

	async function refreshPlayback() {
		try {
			playback = await getPlaybackStatus();
		} catch (err) {
			error = errorMessage(err);
		}
	}

	async function playAudio() {
		if (audioBusy) return;
		audioBusy = true;
		error = null;
		try {
			playback = await playCurrent();
			suppressAutoAdvance = false;
		} catch (err) {
			error = errorMessage(err);
		} finally {
			audioBusy = false;
		}
	}

	async function openKiosk() {
		error = null;
		try {
			await openKioskWindow();
		} catch (err) {
			error = errorMessage(err);
		}
	}

	async function stopAudio() {
		suppressAutoAdvance = true;
		error = null;
		try {
			playback = await stopPlayback(1.5);
		} catch (err) {
			error = errorMessage(err);
		}
	}

	async function startNextAudio() {
		suppressAutoAdvance = true;
		audioBusy = true;
		error = null;
		try {
			playback = await playCurrent();
			suppressAutoAdvance = false;
		} catch (err) {
			error = errorMessage(err);
		} finally {
			audioBusy = false;
		}
	}

	async function advanceTurn() {
		suppressAutoAdvance = true;
		const before = snapshot?.current_playback?.playback_id ?? null;
		await perform(() => nextTurn());
		const current = snapshot?.current_playback;
		if (autoPlay && current && current.playback_id !== before && current.provider === 'youtube') {
			await startNextAudio();
		} else {
			await refreshPlayback();
		}
	}

	async function forceSkipCurrent() {
		suppressAutoAdvance = true;
		await perform(() => hostSkipCurrent());
		await refreshPlayback();
	}

	async function autoAdvance() {
		if (autoAdvancing) return;
		autoAdvancing = true;
		try {
			let snap = snapshot;
			if (!snap) return;
			const previousId = snap.current_playback?.playback_id ?? null;
			if (!snap.current_round) {
				if (snap.pending_proposals.length === 0) return;
				snap = await startNextRound();
				snapshot = snap;
			}
			let nextSnap = await nextTurn();
			let newId = nextSnap.current_playback?.playback_id ?? null;
			if (newId === previousId && nextSnap.pending_proposals.length > 0) {
				nextSnap = await startNextRound();
				nextSnap = await nextTurn();
				newId = nextSnap.current_playback?.playback_id ?? null;
			}
			snapshot = nextSnap;
			const currentPlayback = nextSnap.current_playback;
			if (
				currentPlayback &&
				newId &&
				newId !== previousId &&
				currentPlayback.provider === 'youtube'
			) {
				audioBusy = true;
				error = null;
				try {
					playback = await playCurrent();
					suppressAutoAdvance = false;
				} catch (err) {
					error = errorMessage(err);
				} finally {
					audioBusy = false;
				}
			} else {
				playback = await getPlaybackStatus();
			}
		} catch (err) {
			error = errorMessage(err);
		} finally {
			autoAdvancing = false;
			if (!playback?.playing) suppressAutoAdvance = true;
		}
	}

	async function perform(action: () => Promise<PartySnapshot>, onSuccess?: () => void) {
		if (busy) return;
		busy = true;
		error = null;
		try {
			snapshot = await action();
			onSuccess?.();
		} catch (err) {
			error = errorMessage(err);
		} finally {
			busy = false;
		}
	}

	async function refreshToolchain() {
		error = null;
		try {
			toolchain = await getToolchainStatus();
		} catch (err) {
			error = errorMessage(err);
		}
	}

	function handleJoin(event: SubmitEvent) {
		event.preventDefault();
		const name = joinName.trim();
		if (!name) return;
		void perform(
			() => requestJoin(name),
			() => {
				joinName = '';
			}
		);
	}

	function handleProposal(event: SubmitEvent) {
		event.preventDefault();
		const title = proposalTitle.trim();
		if (!title || !proposalParticipant) return;
		void perform(
			() => submitProposal(proposalParticipant, title),
			() => {
				proposalTitle = '';
			}
		);
	}

	async function handleYouTubeSearch(event: SubmitEvent) {
		event.preventDefault();
		const query = ytQuery.trim();
		if (!query || ytSearching) return;
		ytSearching = true;
		error = null;
		try {
			ytResults = await searchYouTube(query, 8);
			ytSearchedQuery = query;
		} catch (err) {
			error = errorMessage(err);
		} finally {
			ytSearching = false;
		}
	}

	function queueSearchResult(result: YouTubeSearchResult) {
		if (busy || !proposalParticipant) return;
		void perform(() =>
			queueYouTubeResult(proposalParticipant, result.source_id, result.title)
		);
	}

	function openSkip() {
		const elapsed = Number(elapsedSecs);
		if (!Number.isFinite(elapsed) || elapsed < 0) {
			error = 'Elapsed time must be a non-negative number of seconds.';
			return;
		}
		void perform(() => openSkipMotion(elapsed));
	}

	function vote(voter: string, choice: SkipVoteChoice) {
		void perform(() => castVote(voter, choice));
	}

	function policyClass(value: JoinPolicy): string {
		return snapshot?.join_policy === value
			? 'bg-white text-slate-950 shadow-lg shadow-black/30'
			: 'text-slate-300 hover:bg-white/10 hover:text-white';
	}

	function outcomeClass(outcome: string): string {
		switch (outcome) {
			case 'passed':
				return 'border-emerald-400/40 bg-emerald-500/15 text-emerald-200';
			case 'rejected':
				return 'border-rose-400/40 bg-rose-500/15 text-rose-200';
			case 'expired':
				return 'border-amber-400/40 bg-amber-500/15 text-amber-200';
			default:
				return 'border-violet-400/40 bg-violet-500/15 text-violet-200';
		}
	}
</script>

<svelte:head>
	<title>Party Player — Master Console</title>
	<meta
		name="description"
		content="Party Player Master console: fair queue, voting, lobby and Auto-DJ on Linux arm64."
	/>
</svelte:head>

<div class="relative min-h-screen overflow-x-hidden">
	<div
		class="pointer-events-none absolute -top-40 left-1/2 h-96 w-[900px] -translate-x-1/2 rounded-full bg-violet-600/20 blur-3xl"
	></div>

	<main class="relative mx-auto max-w-[1560px] px-4 py-5 sm:px-6 lg:px-8 lg:py-7">
		<header class="mb-6 flex flex-wrap items-center justify-between gap-4">
			<div class="flex items-center gap-3.5">
				<div
					class="flex h-12 w-12 items-center justify-center rounded-2xl bg-gradient-to-br from-violet-500 via-fuchsia-500 to-orange-400 shadow-xl shadow-fuchsia-500/25"
				>
					<Disc3 class="h-6 w-6 text-white" strokeWidth={2.2} />
				</div>
				<div>
					<div class="flex items-center gap-2.5">
						<h1 class="text-xl font-bold tracking-tight text-white sm:text-2xl">Party Player</h1>
						<span class="hidden rounded-full border border-fuchsia-400/30 bg-fuchsia-500/10 px-2 py-0.5 text-[10px] font-bold tracking-[0.16em] text-fuchsia-200 uppercase sm:inline-flex">Master</span>
					</div>
					<p class="mt-0.5 text-sm text-slate-400">
						{snapshot?.party_name ?? 'Loading party…'} · Democratic queue console
					</p>
				</div>
			</div>

			<div class="flex flex-wrap items-center gap-2">
				<span class="{BADGE} border-emerald-400/25 bg-emerald-500/10 text-emerald-200">
					<span class="live-dot h-1.5 w-1.5 rounded-full bg-emerald-400"></span>
					Local party live
				</span>
				{#if appInfo}
					<span class={BADGE}>{appInfo.target}</span>
					<span class={BADGE}>v{appInfo.version}</span>
				{/if}
				<button
					class={buttonClass('secondary', 'sm')}
					onclick={() => void openKiosk()}
					title="Open the read-only party screen in a second window"
				>
					<Monitor class="h-3.5 w-3.5" />
					Party screen
				</button>
				<button
					class={buttonClass('secondary', 'sm')}
					disabled={busy}
					onclick={() => void perform(() => getSnapshot())}
					title="Refresh party snapshot"
				>
					<RefreshCw class="h-3.5 w-3.5" />
					Refresh
				</button>
			</div>
		</header>

		{#if error}
			<div
				role="alert"
				class="rise-in mb-5 flex items-start gap-3 rounded-2xl border border-rose-400/30 bg-rose-500/10 px-4 py-3 text-sm text-rose-100"
			>
				<AlertCircle class="mt-0.5 h-4 w-4 shrink-0" />
				<div class="flex-1">
					<p class="font-semibold">Action failed</p>
					<p class="mt-0.5 text-rose-200/90">{error}</p>
				</div>
				<button
					class="rounded-lg p-1 text-rose-200/70 transition hover:bg-white/10 hover:text-white"
					onclick={() => (error = null)}
					aria-label="Dismiss error"
				>
					<X class="h-4 w-4" />
				</button>
			</div>
		{/if}

		{#if !booted && !error}
			<div class="grid gap-5 lg:grid-cols-3">
				{#each { length: 3 } as _}
					<div class="h-72 animate-pulse rounded-2xl border border-white/5 bg-white/[0.03]"></div>
				{/each}
			</div>
		{:else}
			<div class="grid items-start gap-5 xl:grid-cols-[350px_minmax(0,1fr)_360px]">
				<!-- LEFT: guest server, lobby, members, proposals -->
				<div class="space-y-5">
					<section class={CARD}>
						<div class={CARD_HEADER}>
							<div class="flex h-9 w-9 items-center justify-center rounded-xl bg-emerald-500/15 text-emerald-300">
								<QrCode class="h-4.5 w-4.5" />
							</div>
							<div class="flex-1">
								<h2 class="text-sm font-bold text-white">Guest web &amp; invite</h2>
								<p class="text-xs text-slate-400">Scan to join · no app install</p>
							</div>
							{#if guest?.running}
								<span
									class="inline-flex items-center gap-1.5 rounded-full border border-emerald-400/25 bg-emerald-500/10 px-2 py-0.5 text-[10px] font-bold tracking-wider text-emerald-200 uppercase"
								>
									<span class="live-dot h-1.5 w-1.5 rounded-full bg-emerald-400"></span>
									Live
								</span>
							{/if}
						</div>
						<div class="{CARD_BODY} space-y-4">
							{#if guest?.running && guest.info}
								<div class="flex flex-col items-center gap-3">
									<div
										class="w-full max-w-[236px] rounded-2xl bg-white p-3 shadow-xl shadow-black/30 [&>svg]:h-auto [&>svg]:w-full"
									>
										{@html guest.info.qr_svg}
									</div>
									<p class="text-center text-xs text-slate-400">
										Scan with a phone camera to open the guest page on this Wi-Fi.
									</p>
									<div class="w-full space-y-2">
										<div
											class="flex items-center justify-between gap-2 rounded-xl border border-white/10 bg-slate-950/50 px-3 py-2"
										>
											<span class="truncate font-mono text-[11px] text-slate-300">
												{guest.info.base_url}
											</span>
											<button
												class="rounded-lg p-1.5 text-slate-400 transition hover:bg-white/10 hover:text-white"
												onclick={copyInviteLink}
												title="Copy invite link (includes the secret fragment token)"
												aria-label="Copy invite link"
											>
												<Copy class="h-3.5 w-3.5" />
											</button>
										</div>
										{#if guest.info.mdns_host}
											<p class="text-[11px] text-slate-400">
												mDNS: <span class="font-mono text-slate-300">{guest.info.mdns_host}</span>
											</p>
										{/if}
										{#if guest.info.mdns_error}
											<p class="text-[11px] text-amber-200/80">{guest.info.mdns_error}</p>
										{/if}
										<button
											class={buttonClass('secondary', 'sm', 'w-full')}
											onclick={copyInviteLink}
										>
											<Copy class="h-3.5 w-3.5" />
											Copy invite link
										</button>
										<button
											class={buttonClass('danger', 'sm', 'w-full')}
											disabled={guestBusy}
											onclick={() => void stopGuestAction()}
										>
											Stop guest server
										</button>
									</div>
								</div>

								<div class="rounded-xl border border-white/[0.07] bg-slate-950/40 p-3">
									<div class="flex items-center justify-between gap-2">
										<span class="inline-flex items-center gap-1.5 text-xs font-semibold text-slate-200">
											<Globe class="h-3.5 w-3.5 text-sky-300" />
											Remote access
										</span>
										{#if guest.tunnel.active}
											<span
												class="rounded-full border border-amber-400/30 bg-amber-500/15 px-2 py-0.5 text-[10px] font-bold tracking-wider text-amber-200 uppercase"
											>
												Internet
											</span>
										{:else}
											<span class="text-[10px] font-semibold tracking-wider text-slate-500 uppercase">
												Off
											</span>
										{/if}
									</div>

									{#if guest.tunnel.active && guest.tunnel.public_url}
										<p class="mt-2 text-[11px] leading-relaxed text-amber-100">
											This party is reachable from the Internet through OpenTunnel while active. Share the
											public invite link only with trusted guests.
										</p>
										{#if publicInviteUrl}
											<div class="mt-2 flex gap-2">
												<input
													class="{INPUT} font-mono text-[10px]"
													readonly
													value={publicInviteUrl}
													aria-label="Public invite URL"
												/>
												<button
													class={buttonClass('secondary', 'sm', 'shrink-0 px-2')}
													onclick={() => void copyText(publicInviteUrl)}
													title="Copy public invite link"
												>
													<Copy class="h-3.5 w-3.5" />
												</button>
											</div>
										{/if}
										<button
											class={buttonClass('danger', 'sm', 'mt-2 w-full')}
											disabled={guestBusy}
											onclick={() => void stopTunnelAction()}
										>
											Stop remote access
										</button>
									{:else}
										<button
											class={buttonClass('secondary', 'sm', 'mt-2 w-full')}
											disabled={guestBusy}
											onclick={() => void startTunnelAction()}
										>
											<Globe class="h-3.5 w-3.5" />
											Expose via OpenTunnel
										</button>
										<p class="mt-2 text-[11px] leading-relaxed text-slate-500">
											Requires explicit consent. A public HTTPS/WSS URL is created and closed when you stop
											it or stop the guest server.
										</p>
									{/if}
									{#if guest.tunnel.error}
										<p class="mt-2 text-[11px] text-rose-200">{guest.tunnel.error}</p>
									{/if}
								</div>
							{:else}
								<p class="text-xs leading-relaxed text-slate-400">
									Start the embedded guest server so phones can join by scanning a QR code. LAN and mDNS
									work by default; remote access through OpenTunnel is opt-in.
								</p>
								<button
									class={buttonClass('primary', 'md', 'w-full')}
									disabled={guestBusy}
									onclick={() => void startGuestAction()}
								>
									<QrCode class="h-4 w-4" />
									Start guest server
								</button>
							{/if}
						</div>
					</section>

					<section class={CARD}>
						<div class={CARD_HEADER}>
							<div class="flex h-9 w-9 items-center justify-center rounded-xl bg-violet-500/15 text-violet-300">
								<Users class="h-4.5 w-4.5" />
							</div>
							<div>
								<h2 class="text-sm font-bold text-white">Lobby &amp; members</h2>
								<p class="text-xs text-slate-400">Admission policy and guest requests</p>
							</div>
						</div>
						<div class="{CARD_BODY} space-y-4">
							<div>
								<span class={LABEL}>Who can join?</span>
								<div class="grid grid-cols-3 gap-1 rounded-xl border border-white/10 bg-slate-950/50 p-1">
									{#each joinPolicies as policy}
										<button
											class="rounded-lg px-2 py-1.5 text-xs font-semibold transition {policyClass(policy.value)}"
											disabled={busy}
											title={policy.hint}
											onclick={() => void perform(() => setJoinPolicy(policy.value))}
										>
											{policy.label}
										</button>
									{/each}
								</div>
							</div>

							<form onsubmit={handleJoin} class="space-y-2">
								<label class={LABEL} for="join-name">Guest join request</label>
								<div class="flex gap-2">
									<input
										id="join-name"
										class={INPUT}
										placeholder="Guest display name"
										maxlength="32"
										autocomplete="off"
										bind:value={joinName}
									/>
									<button
										type="submit"
										class={buttonClass('primary', 'md', 'shrink-0')}
										disabled={busy || !joinName.trim()}
									>
										<UserPlus class="h-4 w-4" />
										Join
									</button>
								</div>
								<p class="text-[11px] leading-relaxed text-slate-500">
									Simulates a guest web join request until the embedded guest server is wired in.
								</p>
							</form>

							{#if pendingJoins.length > 0}
								<div>
									<span class={LABEL}>Pending approval · {pendingJoins.length}</span>
									<ul class="space-y-2">
										{#each pendingJoins as request (request.participant)}
											<li
												class="rise-in flex items-center justify-between gap-2 rounded-xl border border-amber-400/20 bg-amber-500/[0.07] px-3 py-2"
											>
												<div class="min-w-0">
													<p class="truncate text-sm font-semibold text-amber-50">{request.display_name}</p>
													<p class="font-mono text-[10px] text-amber-200/60">{request.participant}</p>
												</div>
												<div class="flex shrink-0 gap-1">
													<button
														class={buttonClass('success', 'sm', 'px-2')}
														disabled={busy}
														onclick={() => void perform(() => approveJoin(request.participant))}
														title="Approve guest"
													>
														<Check class="h-3.5 w-3.5" />
													</button>
													<button
														class={buttonClass('danger', 'sm', 'px-2')}
														disabled={busy}
														onclick={() => void perform(() => rejectJoin(request.participant))}
														title="Reject guest"
													>
														<X class="h-3.5 w-3.5" />
													</button>
												</div>
											</li>
										{/each}
									</ul>
								</div>
							{/if}

							<div>
								<span class={LABEL}>Members · {members.length}</span>
								{#if members.length === 0}
									<div class="rounded-xl border border-dashed border-white/10 px-3 py-4 text-center text-xs text-slate-500">
										No approved members yet. Add a guest above.
									</div>
								{:else}
									<ul class="space-y-1.5">
										{#each members as member (member.participant)}
											<li class="flex items-center justify-between gap-2 rounded-xl bg-white/[0.03] px-3 py-2">
												<div class="flex min-w-0 items-center gap-2.5">
													<span
														class="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-gradient-to-br from-violet-500/70 to-fuchsia-500/70 text-[11px] font-bold text-white uppercase"
													>
														{member.display_name.slice(0, 1)}
													</span>
													<span class="truncate text-sm font-medium text-slate-100">{member.display_name}</span>
												</div>
												<span class="rounded-full bg-white/[0.06] px-2 py-0.5 text-[11px] font-semibold text-slate-300">
													{member.pending_count} queued
												</span>
											</li>
										{/each}
									</ul>
								{/if}
							</div>
						</div>
					</section>

					<section class={CARD}>
						<div class={CARD_HEADER}>
							<div class="flex h-9 w-9 items-center justify-center rounded-xl bg-fuchsia-500/15 text-fuchsia-300">
								<Music2 class="h-4.5 w-4.5" />
							</div>
							<div>
								<h2 class="text-sm font-bold text-white">Add a proposal</h2>
								<p class="text-xs text-slate-400">Manual track entry for the console</p>
							</div>
						</div>
						<div class={CARD_BODY}>
							<form onsubmit={handleProposal} class="space-y-3">
								<div>
									<label class={LABEL} for="proposal-participant">Participant</label>
									<select
										id="proposal-participant"
										class={INPUT}
										bind:value={proposalParticipant}
										disabled={members.length === 0}
									>
										{#each members as member (member.participant)}
											<option value={member.participant}>{member.display_name}</option>
										{/each}
									</select>
								</div>
								<div>
									<label class={LABEL} for="proposal-title">Track title</label>
									<input
										id="proposal-title"
										class={INPUT}
										placeholder="e.g. Daft Punk — One More Time"
										maxlength="120"
										autocomplete="off"
										bind:value={proposalTitle}
										disabled={members.length === 0}
									/>
								</div>
								<button
									type="submit"
									class={buttonClass('primary', 'md', 'w-full')}
									disabled={busy || members.length === 0 || !proposalTitle.trim()}
								>
									<Sparkles class="h-4 w-4" />
									Add to queue
								</button>
								<p class="text-[11px] leading-relaxed text-slate-500">
									Use YouTube search below (innertube-rs) or enter a manual title.
								</p>
							</form>
						</div>
					</section>

					<section class={CARD}>
						<div class={CARD_HEADER}>
							<div class="flex h-9 w-9 items-center justify-center rounded-xl bg-rose-500/15 text-rose-300">
								<Search class="h-4.5 w-4.5" />
							</div>
							<div class="flex-1">
								<h2 class="text-sm font-bold text-white">YouTube search</h2>
								<p class="text-xs text-slate-400">In-process via innertube-rs · no external binary</p>
							</div>
						</div>
						<div class="{CARD_BODY} space-y-3">
							<form onsubmit={handleYouTubeSearch} class="flex gap-2">
								<label class="sr-only" for="yt-query">Search YouTube</label>
								<input
									id="yt-query"
									class={INPUT}
									placeholder="Search YouTube…"
									maxlength="200"
									autocomplete="off"
									bind:value={ytQuery}
								/>
								<button
									type="submit"
									class={buttonClass('secondary', 'md', 'shrink-0')}
									disabled={ytSearching || !ytQuery.trim()}
								>
									{#if ytSearching}
										<RefreshCw class="h-4 w-4 animate-spin" />
										Searching
									{:else}
										<Search class="h-4 w-4" />
										Search
									{/if}
								</button>
							</form>

							{#if ytSearchedQuery && ytResults.length === 0 && !ytSearching}
								<p class="rounded-xl border border-dashed border-white/10 px-3 py-3 text-center text-xs text-slate-500">
									No video results for “{ytSearchedQuery}”.
								</p>
							{:else if ytResults.length > 0}
								<ul class="max-h-80 space-y-2 overflow-y-auto pr-1">
									{#each ytResults as result (result.source_id)}
										<li class="flex items-start gap-2.5 rounded-xl border border-white/[0.06] bg-slate-950/40 px-3 py-2.5">
											<div class="min-w-0 flex-1">
												<p class="line-clamp-2 text-xs leading-snug font-semibold text-slate-100">
													{result.title}
												</p>
												<p class="mt-1 truncate text-[11px] text-slate-500">
													{result.author ?? 'Unknown author'} · {formatDuration(result.duration_secs)}
												</p>
											</div>
											<button
												class={buttonClass('primary', 'sm', 'shrink-0 px-2.5')}
												disabled={busy || members.length === 0}
												onclick={() => queueSearchResult(result)}
												title={members.length === 0
													? 'Approve a member first'
													: 'Add this video to the fair queue'}
											>
												Queue
											</button>
										</li>
									{/each}
								</ul>
								<p class="text-[11px] text-slate-500">
									Results are queued by title in this console; source id resolution and playback arrive with the media layer.
								</p>
							{:else}
								<p class="text-[11px] leading-relaxed text-slate-500">
									Uses the embedded InnerTube client (search + audio stream resolution). First search boots the session and may take a few seconds.
								</p>
							{/if}
						</div>
					</section>
				</div>

				<!-- CENTER: now playing, voting, queue -->
				<div class="space-y-5">
					<section class="relative overflow-hidden rounded-2xl border border-white/10 bg-slate-900/70 p-5 shadow-2xl shadow-black/40 backdrop-blur-xl sm:p-6">
						<div
							class="pointer-events-none absolute -top-24 right-0 h-56 w-56 rounded-full bg-fuchsia-500/20 blur-3xl"
						></div>
						<div class="relative flex flex-wrap items-start justify-between gap-3">
							<div class="flex items-center gap-2">
								<span class="inline-flex items-center gap-1.5 rounded-full border border-fuchsia-400/30 bg-fuchsia-500/10 px-2.5 py-1 text-[10px] font-bold tracking-[0.16em] text-fuchsia-200 uppercase">
									<Radio class="h-3 w-3" />
									Now playing
								</span>
								{#if current}
									<span class="text-xs text-slate-400">Round {current.round} · {current.provider}</span>
								{/if}
							</div>
							<div class="flex flex-wrap items-center gap-2">
								<button
									class={buttonClass('secondary', 'sm')}
									disabled={busy || roundActive || pendingProposals.length === 0}
									onclick={() => void perform(() => startNextRound())}
									title={roundActive ? 'Finish the current round first' : 'Start a new fairness round'}
								>
									<Play class="h-3.5 w-3.5" />
									Start round
								</button>
								<button
									class={buttonClass('secondary', 'sm')}
									disabled={busy || !roundActive}
									onclick={() => void advanceTurn()}
									title="Grant the next turn in the active round"
								>
									<SkipForward class="h-3.5 w-3.5" />
									Next turn
								</button>
								<button
									class={buttonClass(autoPlay ? 'success' : 'secondary', 'sm')}
									onclick={() => (autoPlay = !autoPlay)}
									title="Automatically start the next YouTube turn when the current track ends"
								>
									<Sparkles class="h-3.5 w-3.5" />
									Auto-play {autoPlay ? 'on' : 'off'}
								</button>
								{#if current}
									<button
										class={buttonClass('danger', 'sm')}
										disabled={busy}
										onclick={() => void forceSkipCurrent()}
										title="Host override: end the current track immediately"
									>
										<ShieldAlert class="h-3.5 w-3.5" />
										Force skip
									</button>
								{/if}
							</div>
						</div>

						{#if current}
							<div class="rise-in relative mt-5">
								<p class="text-[11px] font-semibold tracking-[0.14em] text-slate-500 uppercase">Current track</p>
								<h2 class="mt-1.5 text-2xl leading-tight font-extrabold tracking-tight text-white sm:text-3xl">
									{current.title}
								</h2>
								<p class="mt-2 text-sm text-slate-400">
									Proposed by
									<span class="font-semibold text-slate-200">{current.display_name ?? current.participant}</span>
								</p>
								<p class="mt-1 font-mono text-[10px] text-slate-600">{current.playback_id}</p>
								<div class="mt-4 flex flex-wrap items-center gap-2">
									<button
										class={buttonClass('primary', 'sm')}
										disabled={audioBusy || current.provider !== 'youtube'}
										onclick={() => void playAudio()}
										title={current.provider === 'youtube'
											? 'Resolve, download (cached) and play with a 1.5 s fade-in'
											: 'Only YouTube proposals have a resolvable audio source'}
									>
										<Volume2 class="h-3.5 w-3.5" />
										{audioBusy ? 'Preparing…' : playback?.playing ? 'Restart audio' : 'Play audio'}
									</button>
									<button
										class={buttonClass('secondary', 'sm')}
										disabled={!playback?.playing}
										onclick={() => void stopAudio()}
										title="Fade out over 1.5 s"
									>
										<Square class="h-3.5 w-3.5" />
										Fade out
									</button>
									{#if playback?.playing}
										<span class="inline-flex items-center gap-1.5 text-[11px] font-medium text-emerald-200">
											<span class="live-dot h-1.5 w-1.5 rounded-full bg-emerald-400"></span>
											{playback.paused ? 'Paused' : 'Audio playing'}
											{#if playback.position_secs != null}
												· {formatDuration(playback.position_secs)}
											{/if}
										</span>
									{:else if current.provider !== 'youtube'}
										<span class="text-[11px] text-slate-500">
											Manual proposal — queue a YouTube result to play audio.
										</span>
									{:else}
										<span class="text-[11px] text-slate-500">Audio idle · plays via rodio, cached locally</span>
									{/if}
								</div>
							</div>
						{:else}
							<div class="relative mt-6 flex flex-col items-center justify-center rounded-2xl border border-dashed border-white/10 bg-slate-950/30 px-4 py-8 text-center">
								<div class="flex h-14 w-14 items-center justify-center rounded-full bg-white/[0.04] text-slate-500">
									<Disc3 class="h-7 w-7" />
								</div>
								<p class="mt-3 text-sm font-semibold text-slate-200">Nothing is playing yet</p>
								<p class="mt-1 max-w-md text-xs leading-relaxed text-slate-500">
									Approve a member, add at least one proposal, start a round, then grant the first turn.
								</p>
							</div>
						{/if}

						{#if current}
							<div class="relative mt-6 border-t border-white/[0.07] pt-5">
								<div class="flex flex-wrap items-center justify-between gap-3">
									<div class="flex items-center gap-2">
										<Vote class="h-4 w-4 text-violet-300" />
										<h3 class="text-sm font-bold text-white">Skip vote</h3>
										<span class="text-xs text-slate-500">current track only · strict majority</span>
									</div>
									{#if skip}
										<span
											class="rounded-full border px-2.5 py-1 text-[11px] font-bold uppercase tracking-wider {outcomeClass(skip.outcome)}"
										>
											{skip.outcome}
										</span>
									{/if}
								</div>

								{#if !skip}
									<div class="mt-3 flex flex-wrap items-end gap-3">
										<div class="w-32">
											<label class={LABEL} for="elapsed">Elapsed (s)</label>
											<input
												id="elapsed"
												type="number"
												min="0"
												step="1"
												class={INPUT}
												bind:value={elapsedSecs}
											/>
										</div>
										<button
											class={buttonClass('secondary', 'md')}
											disabled={busy || members.length === 0}
											onclick={openSkip}
										>
											<Timer class="h-4 w-4" />
											Open skip motion
										</button>
										<p class="max-w-sm pb-2 text-[11px] leading-relaxed text-slate-500">
											Grace window: min(30 s, 20 % of track) — with default 30 s, use elapsed ≥ 30 s.
										</p>
									</div>
								{:else}
									<div class="mt-4 space-y-3">
										<div class="flex items-baseline justify-between text-xs text-slate-400">
											<span>
												<span class="text-base font-bold text-white">{skip.yes_votes}</span>
												yes / {skip.eligible_voters} eligible
											</span>
											<span>{threshold} needed to pass · {skip.votes_cast} voted</span>
										</div>
										<div class="h-2.5 overflow-hidden rounded-full bg-white/[0.06]">
											<div
												class="h-full rounded-full bg-gradient-to-r from-emerald-400 to-teal-300 transition-all duration-300"
												style="width: {yesPct}%"
											></div>
										</div>
										<div class="flex flex-wrap gap-2 text-[11px] text-slate-400">
											<span class="rounded-lg bg-white/[0.04] px-2 py-1">Yes {skip.yes_votes}</span>
											<span class="rounded-lg bg-white/[0.04] px-2 py-1">No {skip.no_votes}</span>
											<span class="rounded-lg bg-white/[0.04] px-2 py-1">Pending {skip.eligible_voters - skip.votes_cast}</span>
										</div>

										{#if skip.open}
											<div class="rounded-xl border border-white/[0.07] bg-slate-950/40 p-3">
												<p class="text-[11px] font-semibold tracking-[0.12em] text-slate-400 uppercase">
													Simulate guest ballots
												</p>
												<ul class="mt-2 space-y-1.5">
													{#each members as member (member.participant)}
														<li class="flex items-center justify-between gap-2 rounded-lg px-1 py-1">
															<span class="text-sm text-slate-200">{member.display_name}</span>
															<div class="flex gap-1.5">
																<button
																	class={buttonClass('success', 'sm')}
																	disabled={busy}
																	onclick={() => vote(member.participant, 'yes')}
																>
																	Yes
																</button>
																<button
																	class={buttonClass('danger', 'sm')}
																	disabled={busy}
																	onclick={() => vote(member.participant, 'no')}
																>
																	No
																</button>
															</div>
														</li>
													{/each}
												</ul>
												<p class="mt-2 text-[11px] text-slate-500">
													In production, guests cast these ballots from their own phone browser.
												</p>
											</div>
										{:else if skip.outcome === 'passed'}
											<p class="rounded-xl border border-emerald-400/20 bg-emerald-500/10 px-3 py-2 text-xs text-emerald-100">
												Majority reached. The playback layer fades out on the next downbeat; use Force skip in this console to end it now.
											</p>
										{:else if skip.outcome === 'rejected'}
											<p class="rounded-xl border border-rose-400/20 bg-rose-500/10 px-3 py-2 text-xs text-rose-100">
												Motion rejected. The current track keeps playing.
											</p>
										{/if}
									</div>
								{/if}
							</div>
						{/if}
					</section>

					<section class={CARD}>
						<div class={CARD_HEADER}>
							<div class="flex h-9 w-9 items-center justify-center rounded-xl bg-sky-500/15 text-sky-300">
								<ListMusic class="h-4.5 w-4.5" />
							</div>
							<div class="flex-1">
								<h2 class="text-sm font-bold text-white">Fair queue</h2>
								<p class="text-xs text-slate-400">One turn per participant per round, rotating order</p>
							</div>
							<span class={BADGE}>{pendingProposals.length} pending</span>
						</div>
						<div class="{CARD_BODY} space-y-4">
							{#if snapshot?.current_round}
								<div class="rounded-xl border border-white/[0.07] bg-slate-950/40 p-3">
									<div class="flex items-center justify-between gap-2">
										<span class="text-xs font-semibold text-slate-300">
											Round {snapshot.current_round.number} · active
										</span>
										<span class="text-[11px] text-slate-500">Eligible order</span>
									</div>
									<div class="mt-2.5 flex flex-wrap gap-1.5">
										{#each roundOrderNames as name, index}
											<span
												class="inline-flex items-center gap-1.5 rounded-full border border-white/10 bg-white/[0.05] px-2.5 py-1 text-xs font-medium text-slate-200"
											>
												<span class="font-mono text-[10px] text-violet-300">{index + 1}</span>
												{name}
											</span>
										{/each}
									</div>
								</div>
							{:else}
								<div class="rounded-xl border border-dashed border-white/10 px-3 py-3 text-xs text-slate-500">
									No active round. Pending proposals are scheduled when you start the next round.
								</div>
							{/if}

							<div>
								<span class={LABEL}>Pending proposals</span>
								{#if pendingProposals.length === 0}
									<div class="rounded-xl border border-dashed border-white/10 px-3 py-5 text-center text-xs text-slate-500">
										Queue is empty. Add a proposal from the left panel.
									</div>
								{:else}
									<ol class="space-y-2">
										{#each pendingProposals as proposal, index (proposal.proposal_id)}
											<li
												class="rise-in flex items-center gap-3 rounded-xl border border-white/[0.06] bg-white/[0.03] px-3 py-2.5"
											>
												<span class="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-violet-500/15 font-mono text-xs font-bold text-violet-200">
													{index + 1}
												</span>
												<div class="min-w-0 flex-1">
													<p class="truncate text-sm font-semibold text-slate-100">{proposal.title}</p>
													<p class="text-[11px] text-slate-500">
														{proposal.display_name} · submitted #{proposal.submitted_seq}
													</p>
												</div>
												<span class="rounded-full bg-white/[0.05] px-2 py-0.5 font-mono text-[10px] text-slate-400">
													{proposal.proposal_id}
												</span>
											</li>
										{/each}
									</ol>
								{/if}
							</div>
						</div>
					</section>
				</div>

				<!-- RIGHT: audit, toolchain, about -->
				<div class="space-y-5">
					<section class={CARD}>
						<div class={CARD_HEADER}>
							<div class="flex h-9 w-9 items-center justify-center rounded-xl bg-amber-500/15 text-amber-300">
								<ScrollText class="h-4.5 w-4.5" />
							</div>
							<div class="flex-1">
								<h2 class="text-sm font-bold text-white">Audit trail</h2>
								<p class="text-xs text-slate-400">Append-only, sequence-numbered</p>
							</div>
						</div>
						<div class="{CARD_BODY} max-h-[420px] overflow-y-auto">
							{#if auditEntries.length === 0}
								<p class="rounded-xl border border-dashed border-white/10 px-3 py-4 text-center text-xs text-slate-500">
									No events yet. Actions taken in the console appear here.
								</p>
							{:else}
								<ol class="space-y-2.5">
									{#each auditEntries.slice(0, 14) as entry (entry.sequence)}
										<li class="rise-in flex items-start gap-2.5">
											<span class="mt-0.5 w-7 shrink-0 text-right font-mono text-[10px] text-slate-600">
												#{entry.sequence}
											</span>
											<span class="mt-1.5 h-1.5 w-1.5 shrink-0 rounded-full bg-violet-400/80"></span>
											<div class="min-w-0">
												<p class="text-xs leading-relaxed text-slate-200">{auditSummary(entry.event)}</p>
												<p class="font-mono text-[10px] text-slate-600">{entry.event.type}</p>
											</div>
										</li>
									{/each}
								</ol>
							{/if}
						</div>
					</section>

					<section class={CARD}>
						<div class={CARD_HEADER}>
							<div class="flex h-9 w-9 items-center justify-center rounded-xl bg-teal-500/15 text-teal-300">
								<Wrench class="h-4.5 w-4.5" />
							</div>
							<div class="flex-1">
								<h2 class="text-sm font-bold text-white">Managed toolchain</h2>
								<p class="text-xs text-slate-400">Desktop media tools (verified, rollback-safe)</p>
							</div>
							<button
								class="rounded-lg p-1.5 text-slate-400 transition hover:bg-white/10 hover:text-white"
								onclick={() => void refreshToolchain()}
								title="Refresh toolchain status"
								aria-label="Refresh toolchain status"
							>
								<RefreshCw class="h-3.5 w-3.5" />
							</button>
						</div>
						<div class="{CARD_BODY} space-y-3">
							{#if toolchain?.error}
								<p class="rounded-xl border border-amber-400/20 bg-amber-500/10 px-3 py-2 text-xs text-amber-100">
									{toolchain.error}
								</p>
							{/if}
							{#if toolchain && toolchain.components.length > 0}
								<div class="flex items-center gap-2">
									<span class={BADGE}>{toolchain.updates_frozen ? 'Updates frozen' : 'Updates allowed'}</span>
								</div>
								<ul class="space-y-2">
									{#each toolchain.components as component (component.id)}
										<li class="rounded-xl border border-white/[0.07] bg-slate-950/40 px-3 py-2.5">
											<div class="flex items-center justify-between gap-2">
												<span class="text-sm font-semibold text-slate-100">{component.id}</span>
												<span class="font-mono text-[11px] text-teal-200">{component.active_version}</span>
											</div>
											<p class="mt-0.5 font-mono text-[10px] text-slate-500">{component.target}</p>
											<p class="mt-1 text-[11px] text-slate-400">
												Binaries: {component.binaries.join(', ') || '—'}
											</p>
											{#if component.previous_version}
												<p class="text-[11px] text-slate-500">Rollback available: {component.previous_version}</p>
											{/if}
										</li>
									{/each}
								</ul>
							{:else}
								<div class="rounded-xl border border-dashed border-white/10 px-3 py-3">
									<p class="text-xs font-semibold text-slate-200">No toolchain installed in this data dir</p>
									<p class="mt-1 text-[11px] leading-relaxed text-slate-500">
										Install yt-dlp + Deno with <code class="rounded bg-white/[0.06] px-1 py-0.5 font-mono text-[10px] text-teal-200">party-toolchain install yt-dlp</code>.
										The app reads the toolchain root from <code class="font-mono text-[10px] text-slate-400">PARTY_PLAYER_TOOLCHAIN_DIR</code> or its app-data directory.
									</p>
								</div>
							{/if}
							{#if toolchain}
								<p class="truncate font-mono text-[10px] text-slate-600" title={toolchain.root}>{toolchain.root}</p>
							{/if}
						</div>
					</section>

					<section class={CARD}>
						<div class={CARD_BODY}>
							<div class="flex items-center gap-2 text-xs text-slate-400">
								<RotateCcw class="h-3.5 w-3.5 text-slate-500" />
								<span>
									M0/MVP foundation console · party-core, party-node and party-toolchain are wired.
									Playback, guest web server and media providers arrive in the next specs.
								</span>
							</div>
						</div>
					</section>
				</div>
			</div>
		{/if}
	</main>
</div>
