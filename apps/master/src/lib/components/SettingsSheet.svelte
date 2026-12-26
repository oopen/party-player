<script lang="ts">
	import { tick } from 'svelte';
	import { fade, fly } from 'svelte/transition';
	import { cubicOut } from 'svelte/easing';
	import {
		Check,
		Copy,
		Disc3,
		Globe,
		LoaderCircle,
		Power,
		RotateCw,
		ScrollText,
		ShieldCheck,
		Sparkles,
		Square,
		UserMinus,
		Users,
		Volume2,
		Wifi,
		X
	} from '@lucide/svelte';
	import {
		auditSummary,
		publicInviteUrl,
		type AppInfo,
		type JoinPolicy,
		type MemberView,
		type PartySnapshot,
		type RuntimeStatus
	} from '../api';
	import { EYEBROW, buttonClass } from '../ui';
	import Avatar from './Avatar.svelte';
	import ConfirmDialog from './ConfirmDialog.svelte';
	import VolumeControl from './VolumeControl.svelte';

	interface Props {
		open: boolean;
		snapshot: PartySnapshot | null;
		runtime: RuntimeStatus | null;
		appInfo: AppInfo | null;
		volume: number;
		actionBusy: boolean;
		runtimeBusy: boolean;
		onclose: () => void;
		onvolumeinput: (value: number) => void;
		onvolumecommit: () => void;
		onpolicy: (policy: JoinPolicy) => void;
		onapprove: (participant: string) => void;
		onreject: (participant: string) => void;
		onkick: (participant: string) => Promise<void>;
		onstart: () => void;
		onstop: () => void;
		onrestart: () => void;
		oncopy: (value: string, label: string) => void;
	}

	let {
		open,
		snapshot,
		runtime,
		appInfo,
		volume,
		actionBusy,
		runtimeBusy,
		onclose,
		onvolumeinput,
		onvolumecommit,
		onpolicy,
		onapprove,
		onreject,
		onkick,
		onstart,
		onstop,
		onrestart,
		oncopy
	}: Props = $props();

	const POLICIES: { value: JoinPolicy; label: string; hint: string }[] = [
		{
			value: 'open',
			label: 'Open',
			hint: 'Open lets guests join and queue immediately.'
		},
		{
			value: 'approval_required',
			label: 'Approval required',
			hint: 'New guests wait until you approve them in Members below.'
		},
		{
			value: 'closed',
			label: 'Closed',
			hint: 'No new guests can join until you pick another rule.'
		}
	];

	const reducedMotion =
		typeof window !== 'undefined' &&
		typeof window.matchMedia === 'function' &&
		window.matchMedia('(prefers-reduced-motion: reduce)').matches;

	let panelEl = $state<HTMLElement | null>(null);
	let closeBtnEl = $state<HTMLButtonElement | null>(null);
	let confirmKick = $state<MemberView | null>(null);
	let kickBusy = $state(false);
	let wasOpen = false;

	const policy = $derived<JoinPolicy>(snapshot?.join_policy ?? 'open');
	const policyHint = $derived(
		POLICIES.find((option) => option.value === policy)?.hint ?? POLICIES[0].hint
	);
	const members = $derived(snapshot?.members ?? []);
	const pendingJoins = $derived(snapshot?.pending_joins ?? []);
	const auditEntries = $derived([...(snapshot?.audit ?? [])].reverse().slice(0, 20));
	const info = $derived(runtime?.guest_running ? runtime.info : null);
	const tunnel = $derived(runtime?.tunnel ?? null);
	const publicUrl = $derived(publicInviteUrl(info, tunnel));
	const partyActive = $derived(Boolean(runtime?.active));

	$effect(() => {
		if (open && !wasOpen) {
			wasOpen = true;
			void tick().then(() => closeBtnEl?.focus());
		} else if (!open && wasOpen) {
			wasOpen = false;
			confirmKick = null;
			kickBusy = false;
		}
	});

	$effect(() => {
		if (!open) return;
		const previous = document.body.style.overflow;
		document.body.style.overflow = 'hidden';
		return () => {
			document.body.style.overflow = previous;
		};
	});

	function focusableWithin(container: HTMLElement | null): HTMLElement[] {
		if (!container) return [];
		return Array.from(
			container.querySelectorAll<HTMLElement>(
				'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])'
			)
		).filter((element) => element.offsetParent !== null);
	}

	function handleKeydown(event: KeyboardEvent) {
		if (!open) return;
		if (event.key === 'Escape') {
			event.preventDefault();
			if (confirmKick) {
				if (!kickBusy) confirmKick = null;
			} else {
				onclose();
			}
			return;
		}
		if (event.key !== 'Tab') return;
		const container = confirmKick
			? document.querySelector<HTMLElement>('[role="alertdialog"]')
			: panelEl;
		const focusables = focusableWithin(container);
		if (!container) return;
		if (focusables.length === 0) {
			event.preventDefault();
			container.focus();
			return;
		}
		const first = focusables[0];
		const last = focusables[focusables.length - 1];
		const active = document.activeElement as HTMLElement | null;
		if (event.shiftKey) {
			if (active === first || !container.contains(active)) {
				event.preventDefault();
				last.focus();
			}
		} else if (active === last || !container.contains(active)) {
			event.preventDefault();
			first.focus();
		}
	}

	async function confirmKickAction() {
		if (!confirmKick || kickBusy) return;
		const participant = confirmKick.participant;
		kickBusy = true;
		try {
			await onkick(participant);
		} finally {
			kickBusy = false;
			confirmKick = null;
		}
	}
</script>

<svelte:window onkeydown={handleKeydown} />

{#if open}
	<div class="fixed inset-0 z-50">
		<button
			type="button"
			class="absolute inset-0 h-full w-full cursor-default bg-black/65"
			onclick={onclose}
			aria-label="Close settings"
			tabindex="-1"
			transition:fade={{ duration: reducedMotion ? 0 : 180 }}
		></button>

		<div
			bind:this={panelEl}
			role="dialog"
			aria-modal="true"
			aria-labelledby="settings-title"
			tabindex="-1"
			class="absolute inset-y-0 right-0 flex w-full max-w-[500px] flex-col overflow-hidden border-l border-white/[0.08] bg-[#0c0a14] shadow-[-40px_0_90px_-30px_rgba(0,0,0,0.9)] outline-none sm:rounded-l-[30px]"
			transition:fly={{
				x: reducedMotion ? 0 : 56,
				duration: reducedMotion ? 0 : 300,
				easing: cubicOut,
				opacity: 0.3
			}}
		>
			<div
				class="pointer-events-none absolute inset-x-0 top-0 h-px bg-gradient-to-r from-transparent via-fuchsia-400/60 to-transparent"
			></div>
			<div
				class="pointer-events-none absolute -top-28 -left-16 h-56 w-56 rounded-full bg-violet-600/15 hidden"
			></div>

			<header class="relative flex items-center justify-between gap-3 px-6 pt-6 pb-5 sm:px-7">
				<div>
					<p class={EYEBROW}>Host controls</p>
					<h2 id="settings-title" class="mt-1 text-2xl font-extrabold tracking-tight text-white">
						Settings
					</h2>
				</div>
				<button
					bind:this={closeBtnEl}
					type="button"
					class={buttonClass('secondary', 'icon')}
					onclick={onclose}
					aria-label="Close settings"
					title="Close"
				>
					<X class="h-[18px] w-[18px]" />
				</button>
			</header>

			<div class="relative flex-1 space-y-8 overflow-y-auto px-6 pb-10 sm:px-7">
				<!-- Playback -->
				<section aria-labelledby="settings-playback" class="space-y-3">
					<h3
						id="settings-playback"
						class="flex items-center gap-2 text-[11px] font-bold tracking-[0.18em] text-white/45 uppercase"
					>
						<Volume2 class="h-3.5 w-3.5 text-fuchsia-300/80" />
						Playback
					</h3>
					<div class="rounded-2xl border border-white/[0.06] bg-white/[0.035] p-4">
						<div class="flex items-center justify-between gap-2">
							<span class="text-sm font-medium text-white/80">Master volume</span>
						</div>
						<div class="mt-2">
							<VolumeControl
								value={volume}
								oninput={onvolumeinput}
								oncommit={onvolumecommit}
								label="Master volume"
							/>
						</div>
					</div>
					<div
						class="flex items-start gap-3 rounded-2xl border border-white/[0.06] bg-white/[0.02] p-4"
					>
						<span
							class="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border border-fuchsia-400/20 bg-fuchsia-500/10 text-fuchsia-200"
						>
							<Sparkles class="h-4 w-4" />
						</span>
						<div class="min-w-0">
							<p class="text-sm font-semibold text-white/90">Auto-DJ</p>
							<p class="mt-1 text-xs leading-relaxed text-white/50">
								Smart mix — automatic, fades always on. Tracks start on their own and blend into the
								next one, so the room never goes quiet.
							</p>
						</div>
					</div>
				</section>

				<!-- Party rules -->
				<section
					aria-labelledby="settings-rules"
					class="space-y-3 border-t border-white/[0.06] pt-7"
				>
					<h3
						id="settings-rules"
						class="flex items-center gap-2 text-[11px] font-bold tracking-[0.18em] text-white/45 uppercase"
					>
						<ShieldCheck class="h-3.5 w-3.5 text-fuchsia-300/80" />
						Party rules
					</h3>
					<div
						class="grid grid-cols-3 gap-1 rounded-2xl border border-white/[0.07] bg-black/25 p-1"
						role="radiogroup"
						aria-label="Who can join"
					>
						{#each POLICIES as option (option.value)}
							<button
								type="button"
								role="radio"
								aria-checked={policy === option.value}
								class="min-h-10 rounded-xl px-2 py-2 text-xs leading-tight font-semibold transition duration-150 focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-50 {policy ===
								option.value
									? 'bg-accent-gradient text-white shadow-[0_8px_24px_-10px_rgba(217,70,239,0.8)]'
									: 'text-white/55 hover:bg-white/[0.06] hover:text-white'}"
								disabled={actionBusy}
								onclick={() => {
									if (policy !== option.value) onpolicy(option.value);
								}}
							>
								{option.label}
							</button>
						{/each}
					</div>
					<p class="text-xs leading-relaxed text-white/50">{policyHint}</p>
				</section>

				<!-- Access -->
				<section
					aria-labelledby="settings-access"
					class="space-y-3 border-t border-white/[0.06] pt-7"
				>
					<h3
						id="settings-access"
						class="flex items-center gap-2 text-[11px] font-bold tracking-[0.18em] text-white/45 uppercase"
					>
						<Globe class="h-3.5 w-3.5 text-fuchsia-300/80" />
						Access
					</h3>
					<p class="text-xs leading-relaxed text-white/45">
						Guest access is automatic — the local network, mDNS address and internet tunnel start
						and stop with the party.
					</p>

					<div class="space-y-2">
						<!-- LAN -->
						<div
							class="flex items-start gap-3 rounded-2xl border border-white/[0.06] bg-white/[0.03] px-4 py-3"
						>
							<span
								class="mt-1.5 h-2 w-2 shrink-0 rounded-full {info
									? 'bg-emerald-400'
									: partyActive
										? 'live-dot bg-amber-400'
										: 'bg-white/20'}"
							></span>
							<div class="min-w-0 flex-1">
								<div class="flex items-center justify-between gap-2">
									<p class="text-sm font-semibold text-white/85">Local network</p>
									<span
										class="text-[11px] font-semibold {info
											? 'text-emerald-200'
											: partyActive
												? 'text-amber-200'
												: 'text-white/35'}"
									>
										{info ? 'On' : partyActive ? 'Starting…' : 'Off'}
									</span>
								</div>
								{#if info}
									<p class="mt-0.5 truncate font-mono text-[11.5px] text-white/45">
										{info.base_url}
									</p>
								{:else}
									<p class="mt-0.5 text-[11.5px] text-white/40">
										{partyActive ? 'Opening the guest server…' : 'Starts with the party.'}
									</p>
								{/if}
							</div>
						</div>

						<!-- mDNS -->
						<div
							class="flex items-start gap-3 rounded-2xl border border-white/[0.06] bg-white/[0.03] px-4 py-3"
						>
							<span
								class="mt-1.5 h-2 w-2 shrink-0 rounded-full {info?.mdns_host
									? 'bg-emerald-400'
									: info?.mdns_error
										? 'bg-amber-400'
										: 'bg-white/20'}"
							></span>
							<div class="min-w-0 flex-1">
								<div class="flex items-center justify-between gap-2">
									<p class="text-sm font-semibold text-white/85">mDNS address</p>
									<span
										class="text-[11px] font-semibold {info?.mdns_host
											? 'text-emerald-200'
											: info?.mdns_error
												? 'text-amber-200'
												: 'text-white/35'}"
									>
										{info?.mdns_host ? 'On' : info?.mdns_error ? 'Unavailable' : 'Off'}
									</span>
								</div>
								{#if info?.mdns_host}
									<p class="mt-0.5 truncate font-mono text-[11.5px] text-white/45">
										{info.mdns_host}
									</p>
								{:else if info?.mdns_error}
									<p class="mt-0.5 text-[11.5px] leading-relaxed text-amber-100/70">
										{info.mdns_error}
									</p>
								{:else}
									<p class="mt-0.5 text-[11.5px] text-white/40">
										{info
											? 'Not advertised — guests can still join by IP address.'
											: 'Starts with the party.'}
									</p>
								{/if}
							</div>
						</div>

						<!-- OpenTunnel -->
						<div
							class="flex items-start gap-3 rounded-2xl border border-white/[0.06] bg-white/[0.03] px-4 py-3"
						>
							<span
								class="mt-1.5 h-2 w-2 shrink-0 rounded-full {tunnel?.active
									? 'bg-sky-400'
									: tunnel?.error
										? 'bg-amber-400'
										: 'bg-white/20'}"
							></span>
							<div class="min-w-0 flex-1">
								<div class="flex items-center justify-between gap-2">
									<p class="text-sm font-semibold text-white/85">Internet · OpenTunnel</p>
									<span
										class="text-[11px] font-semibold {tunnel?.active
											? 'text-sky-200'
											: tunnel?.error
												? 'text-amber-200'
												: 'text-white/35'}"
									>
										{tunnel?.active ? 'Reachable' : tunnel?.error ? 'Unavailable' : 'Local only'}
									</span>
								</div>
								{#if tunnel?.active}
									{#if publicUrl}
										<div class="mt-1.5 flex items-center gap-2">
											<p class="min-w-0 flex-1 truncate font-mono text-[11.5px] text-sky-50/75">
												{publicUrl}
											</p>
											<button
												type="button"
												class={buttonClass('secondary', 'iconSm')}
												onclick={() => publicUrl && oncopy(publicUrl, 'Public invite link')}
												aria-label="Copy public invite link"
												title="Copy public invite link"
											>
												<Copy class="h-3.5 w-3.5" />
											</button>
										</div>
									{:else}
										<p class="mt-0.5 text-[11.5px] text-white/45">
											Public URL: {tunnel.public_url ?? 'assigning…'}
										</p>
									{/if}
								{:else if tunnel?.error}
									<p class="mt-0.5 text-[11.5px] leading-relaxed text-amber-100/70">
										{tunnel.error}
									</p>
								{:else}
									<p class="mt-0.5 text-[11.5px] text-white/40">
										{partyActive
											? 'No public route yet — guests on this Wi-Fi can still join.'
											: 'Starts with the party.'}
									</p>
								{/if}
							</div>
						</div>
					</div>

					{#if runtime?.error}
						<p
							class="rounded-2xl border border-rose-400/20 bg-rose-500/[0.08] px-4 py-3 text-xs leading-relaxed text-rose-100/85"
						>
							{runtime.error}
						</p>
					{/if}

					<div class="flex flex-wrap gap-2 pt-1">
						{#if partyActive}
							<button
								type="button"
								class={buttonClass('secondary', 'md')}
								onclick={onrestart}
								disabled={runtimeBusy}
							>
								{#if runtimeBusy}
									<LoaderCircle class="h-4 w-4 animate-spin" />
								{:else}
									<RotateCw class="h-4 w-4" />
								{/if}
								Restart party
							</button>
							<button
								type="button"
								class={buttonClass('danger', 'md')}
								onclick={onstop}
								disabled={runtimeBusy}
							>
								<Square class="h-3.5 w-3.5 fill-current" />
								Stop party
							</button>
						{:else}
							<button
								type="button"
								class={buttonClass('primary', 'md')}
								onclick={onstart}
								disabled={runtimeBusy}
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
				</section>

				<!-- Members & moderation -->
				<section
					aria-labelledby="settings-members"
					class="space-y-3 border-t border-white/[0.06] pt-7"
				>
					<h3
						id="settings-members"
						class="flex items-center gap-2 text-[11px] font-bold tracking-[0.18em] text-white/45 uppercase"
					>
						<Users class="h-3.5 w-3.5 text-fuchsia-300/80" />
						Members &amp; moderation
					</h3>

					{#if pendingJoins.length > 0}
						<div class="rounded-2xl border border-amber-300/20 bg-amber-400/[0.06] p-3">
							<p
								class="px-1 text-[11px] font-semibold tracking-[0.14em] text-amber-100/80 uppercase"
							>
								Waiting for approval · {pendingJoins.length}
							</p>
							<ul class="mt-2 space-y-2">
								{#each pendingJoins as request (request.participant)}
									<li class="rise-in flex items-center gap-2.5 rounded-xl bg-black/20 px-2.5 py-2">
										<Avatar name={request.display_name} size="sm" />
										<span class="min-w-0 flex-1 truncate text-sm font-semibold text-amber-50">
											{request.display_name}
										</span>
										{#if policy === 'approval_required'}
											<div class="flex shrink-0 items-center gap-1.5">
												<button
													type="button"
													class={buttonClass('success', 'xs')}
													disabled={actionBusy}
													onclick={() => onapprove(request.participant)}
												>
													<Check class="h-3.5 w-3.5" />
													Approve
												</button>
												<button
													type="button"
													class={buttonClass('danger', 'xs')}
													disabled={actionBusy}
													onclick={() => onreject(request.participant)}
												>
													<X class="h-3.5 w-3.5" />
													Reject
												</button>
											</div>
										{:else}
											<span class="shrink-0 text-[11px] text-amber-100/50">Joining…</span>
										{/if}
									</li>
								{/each}
							</ul>
						</div>
					{/if}

					{#if members.length === 0}
						<div
							class="rounded-2xl border border-dashed border-white/10 px-4 py-6 text-center text-xs text-white/40"
						>
							No members yet. Guests appear here as soon as they join.
						</div>
					{:else}
						<ul class="space-y-2">
							{#each members as member (member.participant)}
								<li
									class="rise-in flex items-center gap-3 rounded-2xl border border-white/[0.05] bg-white/[0.03] px-3.5 py-2.5"
								>
									<Avatar name={member.display_name} size="md" />
									<div class="min-w-0 flex-1">
										<p class="truncate text-sm font-semibold text-white/90">
											{member.display_name}
											{#if member.is_host}
												<span class="ml-1.5 rounded-full border border-fuchsia-300/25 bg-fuchsia-500/10 px-1.5 py-0.5 text-[10px] font-bold tracking-wider text-fuchsia-100 uppercase">Host</span>
											{/if}
										</p>
										<p class="text-[11px] text-white/40">
											{member.played_count ?? 0} played ·
											{member.pending_count === 0
												? 'no tracks queued'
												: `${member.pending_count} ${member.pending_count === 1 ? 'track' : 'tracks'} queued`}
										</p>
									</div>
									{#if !member.is_host}
										<button
											type="button"
											class={buttonClass('danger', 'sm')}
											onclick={() => (confirmKick = member)}
											aria-label="Remove {member.display_name}"
										>
											<UserMinus class="h-3.5 w-3.5" />
											Remove
										</button>
									{/if}
								</li>
							{/each}
						</ul>
					{/if}
				</section>

				<!-- Diagnostics -->
				<section
					aria-labelledby="settings-diagnostics"
					class="space-y-3 border-t border-white/[0.06] pt-7"
				>
					<h3
						id="settings-diagnostics"
						class="flex items-center gap-2 text-[11px] font-bold tracking-[0.18em] text-white/45 uppercase"
					>
						<ScrollText class="h-3.5 w-3.5 text-fuchsia-300/80" />
						Diagnostics
					</h3>
					<div>
						<p class="mb-2 px-1 text-xs font-medium text-white/45">Recent activity</p>
						{#if auditEntries.length === 0}
							<div
								class="rounded-2xl border border-dashed border-white/10 px-4 py-5 text-center text-xs text-white/40"
							>
								Nothing has happened yet.
							</div>
						{:else}
							<ol
								class="max-h-64 space-y-0.5 overflow-y-auto rounded-2xl border border-white/[0.06] bg-black/20 p-2"
							>
								{#each auditEntries as entry (entry.sequence)}
									<li class="flex items-start gap-2.5 rounded-xl px-2 py-2">
										<span
											class="mt-0.5 w-8 shrink-0 text-right font-mono text-[10px] text-white/25"
										>
											#{entry.sequence}
										</span>
										<span class="mt-1.5 h-1.5 w-1.5 shrink-0 rounded-full bg-fuchsia-400/70"></span>
										<p class="min-w-0 flex-1 text-xs leading-relaxed text-white/70">
											{auditSummary(entry.event)}
										</p>
									</li>
								{/each}
							</ol>
						{/if}
					</div>
					<div
						class="flex items-center justify-between gap-3 rounded-2xl border border-white/[0.06] bg-white/[0.025] px-4 py-3"
					>
						<div class="flex min-w-0 items-center gap-2.5">
							<Disc3 class="h-4 w-4 shrink-0 text-white/40" />
							<span class="truncate text-sm font-medium text-white/75">Party Player</span>
						</div>
						{#if appInfo}
							<span class="shrink-0 font-mono text-[11px] text-white/40">
								v{appInfo.version} · {appInfo.target}
							</span>
						{:else}
							<span class="skeleton h-4 w-24 shrink-0 rounded-full"></span>
						{/if}
					</div>
				</section>
			</div>
		</div>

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
	</div>
{/if}
