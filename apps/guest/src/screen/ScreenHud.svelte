<script lang="ts">
	import { onMount } from 'svelte';
	import { Disc3, Globe, Maximize, Minimize, Wifi } from '@lucide/svelte';
	import { Spinner, useI18n } from '@party-player/ui';
	import type { ScreenController } from '../lib/screen-state.svelte';

	type Props = {
		controller: ScreenController;
		fullscreen: boolean;
		onToggleFullscreen: () => void;
	};

	let { controller, fullscreen, onToggleFullscreen }: Props = $props();
	const i18n = useI18n();
	let now = $state(new Date());

	onMount(() => {
		const timer = setInterval(() => {
			if (!document.hidden) now = new Date();
		}, 1000);
		return () => clearInterval(timer);
	});

	const clockLabel = $derived(i18n.formatTime(now, { hour: '2-digit', minute: '2-digit' }));
	const dateLabel = $derived(
		i18n.formatDate(now, { weekday: 'long', day: 'numeric', month: 'long' })
	);
	const tunnelAvailable = $derived(
		Boolean(controller.invite?.public_invite_url && controller.invite?.public_qr_svg)
	);
	const networkLabel = $derived(
		tunnelAvailable ? i18n.t('screen.header.networkRemote') : i18n.t('screen.header.networkLan')
	);
	const networkTitle = $derived(
		tunnelAvailable
			? i18n.t('screen.header.networkRemoteTitle')
			: i18n.t('screen.header.networkLanTitle')
	);
	const connectionLabel = $derived(
		controller.connection === 'live'
			? i18n.t('screen.header.live')
			: i18n.t('screen.header.reconnecting')
	);
</script>

<header
	class="pp-safe-top pp-safe-x flex flex-wrap items-center gap-3 border-b border-white/[0.06] bg-ink-950/90 px-4 pb-3"
>
	<span class="brand-mark" aria-hidden="true">
		<Disc3 class="h-5 w-5" />
	</span>
	<div class="min-w-0 flex-1">
		<p class="text-[10px] font-semibold tracking-[0.18em] text-white/40 uppercase">
			{i18n.t('screen.header.brand')}
		</p>
		<h1 class="truncate text-lg font-black tracking-tight text-white sm:text-2xl">
			{controller.partyName}
		</h1>
	</div>
	<div class="flex flex-wrap items-center justify-end gap-2 text-xs">
		<span
			class={fullscreen
				? 'inline-flex min-h-8 items-center gap-1.5 rounded-full border border-emerald-400/30 bg-emerald-500/15 px-2.5 py-1 font-semibold text-emerald-100'
				: 'inline-flex min-h-8 items-center gap-1.5 rounded-full border border-amber-400/25 bg-amber-500/10 px-2.5 py-1 font-semibold text-amber-100'}
			role="status"
			aria-live="polite"
		>
			{#if controller.connection === 'live'}
				<span class="h-1.5 w-1.5 rounded-full bg-emerald-300" aria-hidden="true"></span>
			{:else}
				<Spinner size="sm" label="" />
			{/if}
			{connectionLabel}
		</span>
		<span
			class={tunnelAvailable
				? 'inline-flex min-h-8 items-center gap-1.5 rounded-full border border-sky-400/25 bg-sky-500/10 px-2.5 py-1 font-semibold text-sky-100'
				: 'inline-flex min-h-8 items-center gap-1.5 rounded-full border border-white/10 bg-white/[0.05] px-2.5 py-1 font-semibold text-white/70'}
			title={networkTitle}
			aria-label={networkTitle}
		>
			{#if tunnelAvailable}
				<Globe class="h-3.5 w-3.5" aria-hidden="true" />
			{:else}
				<Wifi class="h-3.5 w-3.5" aria-hidden="true" />
			{/if}
			{networkLabel}
		</span>
		<span
			class="inline-flex min-h-8 items-center gap-1.5 rounded-full border border-white/10 bg-white/[0.05] px-2.5 py-1 font-semibold text-white/80 tabular-nums"
			role="timer"
			aria-label={i18n.t('screen.header.clockLabel')}
		>
			{clockLabel}
		</span>
		<span
			class="hidden min-h-8 items-center rounded-full border border-white/10 bg-white/[0.04] px-2.5 py-1 text-white/55 sm:inline-flex"
			aria-label={i18n.t('screen.header.dateLabel')}
		>
			{dateLabel}
		</span>
		<button
			type="button"
			class="inline-flex min-h-10 items-center gap-1.5 rounded-full border border-white/10 bg-white/[0.05] px-3 text-xs font-semibold text-white/75 transition hover:bg-white/[0.09] focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none motion-reduce:transition-none"
			aria-pressed={fullscreen ? 'true' : 'false'}
			onclick={onToggleFullscreen}
		>
			{#if fullscreen}
				<Minimize class="h-4 w-4" aria-hidden="true" />
			{:else}
				<Maximize class="h-4 w-4" aria-hidden="true" />
			{/if}
			{fullscreen ? i18n.t('screen.header.exitFullscreen') : i18n.t('screen.header.fullscreen')}
		</button>
	</div>
</header>
