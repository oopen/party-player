<script lang="ts">
	import { onMount } from 'svelte';
	import {
		Clock,
		Disc3,
		ListMusic,
		QrCode,
		Radio,
		Sparkles,
		Users,
		Vote
	} from '@lucide/svelte';
	import {
		formatDuration,
		getGuestServerStatus,
		getPlaybackStatus,
		getSnapshot,
		type GuestServerStatus,
		type PartySnapshot,
		type PlaybackStatus
	} from '../../lib/api';

	let snapshot = $state<PartySnapshot | null>(null);
	let playback = $state<PlaybackStatus | null>(null);
	let guest = $state<GuestServerStatus | null>(null);
	let now = $state(new Date());
	let offline = $state(false);

	const members = $derived(snapshot?.members ?? []);
	const pendingProposals = $derived(snapshot?.pending_proposals ?? []);
	const current = $derived(snapshot?.current_playback ?? null);
	const skip = $derived(snapshot?.skip ?? null);
	const nameById = $derived(new Map(members.map((member) => [member.participant, member.display_name])));
	const roundOrder = $derived(
		(snapshot?.current_round?.eligible_order ?? []).map((id) => nameById.get(id) ?? id)
	);

	onMount(() => {
		let active = true;
		const refresh = async () => {
			try {
				const [snap, audio, guestStatus] = await Promise.all([
					getSnapshot(),
					getPlaybackStatus(),
					getGuestServerStatus()
				]);
				if (!active) return;
				snapshot = snap;
				playback = audio;
				guest = guestStatus;
				offline = false;
			} catch {
				if (active) offline = true;
			}
		};
		void refresh();
		const poll = setInterval(() => void refresh(), 1500);
		const tick = setInterval(() => {
			now = new Date();
		}, 1000);
		return () => {
			active = false;
			clearInterval(poll);
			clearInterval(tick);
		};
	});

	const clock = $derived(
		now.toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' })
	);
</script>

<svelte:head>
	<title>Party Player — Party screen</title>
</svelte:head>

<div class="relative min-h-screen overflow-hidden px-6 py-6 sm:px-10 lg:px-14">
	<div
		class="pointer-events-none absolute -top-44 left-1/3 h-[520px] w-[900px] -translate-x-1/2 rounded-full bg-fuchsia-600/20 blur-3xl"
	></div>
	<div
		class="pointer-events-none absolute -right-32 -bottom-40 h-[420px] w-[620px] rounded-full bg-orange-500/15 blur-3xl"
	></div>

	<main class="relative mx-auto flex min-h-[calc(100vh-3rem)] max-w-[1600px] flex-col gap-6">
		<header class="flex flex-wrap items-center justify-between gap-4">
			<div class="flex items-center gap-4">
				<div
					class="flex h-14 w-14 items-center justify-center rounded-2xl bg-gradient-to-br from-violet-500 via-fuchsia-500 to-orange-400 shadow-2xl shadow-fuchsia-500/25"
				>
					<Disc3 class="h-7 w-7 text-white" />
				</div>
				<div>
					<p class="text-[11px] font-bold tracking-[0.24em] text-fuchsia-200/80 uppercase">
						Party screen · read only
					</p>
					<h1 class="text-2xl font-extrabold tracking-tight text-white sm:text-3xl">
						{snapshot?.party_name ?? 'Party Player'}
					</h1>
				</div>
			</div>
			<div class="flex items-center gap-3">
				{#if offline}
					<span
						class="rounded-full border border-amber-400/30 bg-amber-500/10 px-3 py-1.5 text-xs font-semibold text-amber-200"
					>
						Reconnecting…
					</span>
				{:else}
					<span
						class="inline-flex items-center gap-2 rounded-full border border-emerald-400/25 bg-emerald-500/10 px-3 py-1.5 text-xs font-semibold text-emerald-200"
					>
						<span class="live-dot h-2 w-2 rounded-full bg-emerald-400"></span>
						Live
					</span>
				{/if}
				<span
					class="inline-flex items-center gap-2 rounded-full border border-white/10 bg-white/[0.04] px-4 py-1.5 font-mono text-lg font-bold text-slate-100"
				>
					<Clock class="h-4 w-4 text-slate-400" />
					{clock}
				</span>
			</div>
		</header>

		<div class="grid flex-1 items-stretch gap-6 xl:grid-cols-[minmax(0,1.55fr)_minmax(0,1fr)]">
			<!-- NOW PLAYING HERO -->
			<section
				class="relative flex flex-col justify-between overflow-hidden rounded-[2rem] border border-white/10 bg-slate-900/60 p-8 shadow-2xl shadow-black/40 backdrop-blur-xl sm:p-10"
			>
				<div
					class="pointer-events-none absolute -top-28 -right-16 h-80 w-80 rounded-full bg-violet-500/20 blur-3xl"
				></div>
				<div class="relative">
					<div class="flex items-center gap-3">
						<span
							class="inline-flex items-center gap-2 rounded-full border border-fuchsia-400/30 bg-fuchsia-500/10 px-3 py-1 text-[11px] font-bold tracking-[0.2em] text-fuchsia-200 uppercase"
						>
							<Radio class="h-3.5 w-3.5" />
							Now playing
						</span>
						{#if current}
							<span class="text-sm text-slate-400">Round {current.round}</span>
						{/if}
					</div>

					{#if current}
						<h2
							class="rise-in mt-6 text-4xl leading-[1.08] font-black tracking-tight text-white sm:text-5xl lg:text-6xl"
						>
							{current.title}
						</h2>
						<p class="mt-5 text-lg text-slate-400 sm:text-xl">
							Proposed by
							<span class="font-bold text-slate-100">
								{current.display_name ?? current.participant}
							</span>
						</p>
					{:else}
						<div class="mt-12 flex flex-col items-center justify-center py-10 text-center">
							<div class="flex h-24 w-24 items-center justify-center rounded-full bg-white/[0.04] text-slate-500">
								<Disc3 class="h-12 w-12" />
							</div>
							<p class="mt-6 text-2xl font-bold text-slate-200">Waiting for the next track</p>
							<p class="mt-2 max-w-md text-sm text-slate-500">
								The next turn starts automatically once the queue is running.
							</p>
						</div>
					{/if}
				</div>

				<div class="relative mt-8 flex flex-wrap items-end justify-between gap-4 border-t border-white/[0.07] pt-6">
					<div>
						<p class="text-[11px] font-semibold tracking-[0.18em] text-slate-500 uppercase">Audio</p>
						{#if playback?.playing}
							<p class="mt-1 flex items-center gap-2 text-lg font-bold text-emerald-200">
								<span class="live-dot h-2.5 w-2.5 rounded-full bg-emerald-400"></span>
								{playback.paused ? 'Paused' : 'Playing'}
								{#if playback.position_secs != null}
									<span class="font-mono text-sm text-emerald-100/70">
										· {formatDuration(playback.position_secs)}
									</span>
								{/if}
							</p>
						{:else}
							<p class="mt-1 text-lg font-semibold text-slate-400">Idle</p>
						{/if}
					</div>
					<div class="flex flex-wrap gap-x-8 gap-y-2 text-sm text-slate-400">
						<span class="inline-flex items-center gap-2">
							<Users class="h-4 w-4 text-violet-300" />
							{members.length} {members.length === 1 ? 'participant' : 'participants'}
						</span>
						<span class="inline-flex items-center gap-2">
							<ListMusic class="h-4 w-4 text-sky-300" />
							{pendingProposals.length} queued
						</span>
						{#if skip}
							<span class="inline-flex items-center gap-2">
								<Vote class="h-4 w-4 text-amber-300" />
								Skip vote: {skip.outcome} ({skip.yes_votes}/{skip.eligible_voters})
							</span>
						{/if}
					</div>
				</div>
			</section>

			<!-- SIDE PANELS -->
			<div class="flex flex-col gap-6">
				<section class="rounded-[2rem] border border-white/10 bg-slate-900/60 p-6 shadow-2xl shadow-black/30 backdrop-blur-xl sm:p-7">
					<div class="flex items-center justify-between gap-3">
						<div class="flex items-center gap-2.5">
							<ListMusic class="h-5 w-5 text-sky-300" />
							<h3 class="text-lg font-bold text-white">Up next</h3>
						</div>
						{#if roundOrder.length > 0}
							<div class="flex flex-wrap justify-end gap-1.5">
								{#each roundOrder as name, index}
									<span
										class="inline-flex items-center gap-1 rounded-full border border-white/10 bg-white/[0.05] px-2.5 py-1 text-xs font-medium text-slate-200"
									>
										<span class="font-mono text-[10px] text-violet-300">{index + 1}</span>
										{name}
									</span>
								{/each}
							</div>
						{/if}
					</div>

					{#if pendingProposals.length === 0}
						<p class="mt-5 rounded-2xl border border-dashed border-white/10 px-4 py-8 text-center text-sm text-slate-500">
							The queue is empty. Scan the invite QR code to propose a track.
						</p>
					{:else}
						<ol class="mt-5 space-y-2.5">
							{#each pendingProposals.slice(0, 6) as proposal, index (proposal.proposal_id)}
								<li
									class="rise-in flex items-center gap-3 rounded-2xl border border-white/[0.06] bg-white/[0.03] px-4 py-3"
								>
									<span
										class="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-violet-500/15 font-mono text-sm font-bold text-violet-200"
									>
										{index + 1}
									</span>
									<div class="min-w-0 flex-1">
										<p class="truncate text-base font-semibold text-slate-100">{proposal.title}</p>
										<p class="text-xs text-slate-500">{proposal.display_name}</p>
									</div>
								</li>
							{/each}
						</ol>
						{#if pendingProposals.length > 6}
							<p class="mt-3 text-right text-xs text-slate-500">
								+ {pendingProposals.length - 6} more in the queue
							</p>
						{/if}
					{/if}
				</section>

				<section
					class="rounded-[2rem] border border-white/10 bg-slate-900/60 p-6 shadow-2xl shadow-black/30 backdrop-blur-xl sm:p-7"
				>
					<div class="flex items-center justify-between gap-3">
						<div class="flex items-center gap-2.5">
							<QrCode class="h-5 w-5 text-emerald-300" />
							<h3 class="text-lg font-bold text-white">Join the party</h3>
						</div>
						{#if guest?.running && guest.info}
							<span
								class="inline-flex items-center gap-1.5 rounded-full border border-emerald-400/25 bg-emerald-500/10 px-2.5 py-1 text-[10px] font-bold tracking-wider text-emerald-200 uppercase"
							>
								<span class="live-dot h-1.5 w-1.5 rounded-full bg-emerald-400"></span>
								Invite open
							</span>
						{/if}
					</div>
					{#if guest?.running && guest.info}
						<div class="mt-4 flex flex-col items-center gap-3 sm:flex-row sm:items-start">
							<div class="w-44 shrink-0 rounded-2xl bg-white p-2.5 shadow-xl [&>svg]:h-auto [&>svg]:w-full">
								{@html guest.info.qr_svg}
							</div>
							<div class="min-w-0 flex-1 space-y-2 text-sm text-slate-400">
								<p class="font-semibold text-slate-100">Scan to propose a track</p>
								<p>No app install. Your phone opens the guest page on this Wi-Fi.</p>
								{#if guest.info.mdns_host}
									<p class="font-mono text-[11px] text-slate-400">{guest.info.mdns_host}</p>
								{/if}
								{#if guest.tunnel.active && guest.tunnel.public_url}
									<p class="text-[11px] text-amber-200">
										Remote access is active through OpenTunnel. Ask the host for the public invite link.
									</p>
								{/if}
							</div>
						</div>
					{:else}
						<p class="mt-4 rounded-2xl border border-dashed border-white/10 px-4 py-5 text-sm text-slate-500">
							The host has not opened the guest invite yet. Ask the host to start the guest server in
							the Master console.
						</p>
					{/if}
				</section>

				<section
					class="flex flex-1 flex-col justify-between rounded-[2rem] border border-white/10 bg-slate-900/60 p-6 shadow-2xl shadow-black/30 backdrop-blur-xl sm:p-7"
				>
					<div>
						<div class="flex items-center gap-2.5">
							<Sparkles class="h-5 w-5 text-fuchsia-300" />
							<h3 class="text-lg font-bold text-white">How the night works</h3>
						</div>
						<ul class="mt-4 space-y-2.5 text-sm leading-relaxed text-slate-400">
							<li>• One turn per participant in each round, in rotating order.</li>
							<li>• The queue is fair: nobody jumps ahead of the others.</li>
							<li>• A skip vote only applies to the track currently playing.</li>
							<li>• Propose from your phone — no app install needed.</li>
						</ul>
					</div>
					<p class="mt-6 text-[11px] tracking-[0.18em] text-slate-600 uppercase">
						Party Player · read-only display
					</p>
				</section>
			</div>
		</div>
	</main>
</div>
