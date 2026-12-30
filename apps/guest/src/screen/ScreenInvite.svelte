<script lang="ts">
	import { Copy, Share2 } from '@lucide/svelte';
	import { Surface, useI18n } from '@party-player/ui';
	import type { ScreenController } from '../lib/screen-state.svelte';
	import { formatQrDataUri } from '../lib/screen-state.svelte';

	let { controller }: { controller: ScreenController } = $props();
	const i18n = useI18n();
	let feedback = $state('');
	let feedbackTimer: ReturnType<typeof setTimeout> | null = null;

	const tunnelAvailable = $derived(
		Boolean(controller.invite?.public_invite_url && controller.invite?.public_qr_svg)
	);
	const activeRoute: 'lan' | 'tunnel' = $derived.by(() => {
		if (!tunnelAvailable) return 'lan';
		return controller.routePreference === 'lan' ? 'lan' : 'tunnel';
	});
	const selectedUrl = $derived(
		activeRoute === 'tunnel'
			? (controller.invite?.public_invite_url ?? '')
			: (controller.invite?.lan_invite_url ?? '')
	);
	const selectedSvg = $derived(
		activeRoute === 'tunnel' ? controller.invite?.public_qr_svg : controller.invite?.lan_qr_svg
	);
	const qrData = $derived(formatQrDataUri(selectedSvg));
	const statusLabel = $derived(
		!controller.invite
			? i18n.t('screen.invite.opening')
			: activeRoute === 'tunnel'
				? i18n.t('screen.invite.routeTunnel')
				: tunnelAvailable
					? i18n.t('screen.invite.lanAndTunnel')
					: i18n.t('screen.invite.routeLan')
	);
	const routeHint = $derived.by(() => {
		if (!controller.invite) return i18n.t('screen.invite.opening');
		if (activeRoute === 'tunnel') return i18n.t('screen.invite.hintTunnel');
		if (tunnelAvailable) return i18n.t('screen.invite.hintBoth');
		if (controller.routePreference === 'tunnel')
			return i18n.t('screen.invite.hintTunnelUnavailable');
		return i18n.t('screen.invite.hintLan');
	});

	function showFeedback(message: string) {
		feedback = message;
		if (feedbackTimer) clearTimeout(feedbackTimer);
		feedbackTimer = setTimeout(() => {
			feedback = '';
			feedbackTimer = null;
		}, 3200);
	}

	async function copyLink() {
		if (!selectedUrl) return;
		try {
			if (navigator.clipboard && typeof navigator.clipboard.writeText === 'function') {
				await navigator.clipboard.writeText(selectedUrl);
				showFeedback(i18n.t('screen.invite.copied'));
			} else {
				showFeedback(i18n.t('screen.invite.copyFailed'));
			}
		} catch {
			showFeedback(i18n.t('screen.invite.copyFailed'));
		}
	}

	async function shareLink() {
		if (!selectedUrl) return;
		if (typeof navigator !== 'undefined' && typeof navigator.share === 'function') {
			try {
				await navigator.share({
					title: controller.partyName,
					text: i18n.t('screen.invite.shareText'),
					url: selectedUrl
				});
				return;
			} catch (error) {
				if (error instanceof Error && error.name === 'AbortError') return;
			}
		}
		await copyLink();
	}

	function setRoute(route: 'lan' | 'tunnel') {
		if (route === 'tunnel' && !tunnelAvailable) return;
		controller.routePreference = route;
	}
</script>

<Surface tone="panel" class="p-4" aria-label={i18n.t('screen.invite.title')}>
	<div class="flex items-center justify-between gap-2">
		<h2 class="text-sm font-semibold text-white">{i18n.t('screen.invite.title')}</h2>
		<span
			class="rounded-full border border-white/10 bg-white/[0.05] px-2.5 py-1 text-[11px] font-semibold text-white/60"
		>
			{statusLabel}
		</span>
	</div>
	<div class="mt-3 flex flex-col items-center gap-3 sm:flex-row sm:items-start">
		<div
			class="flex h-40 w-40 shrink-0 items-center justify-center overflow-hidden rounded-2xl border border-white/10 bg-white p-2"
		>
			{#if qrData}
				<img
					src={qrData}
					alt={i18n.t('screen.invite.qrAlt')}
					width="160"
					height="160"
					class="h-full w-full object-contain"
				/>
			{:else}
				<span class="text-center text-xs text-ink-900">
					{controller.invite
						? i18n.t('screen.invite.unavailable')
						: i18n.t('screen.invite.loadingQr')}
				</span>
			{/if}
		</div>
		<div class="flex min-w-0 flex-1 flex-col gap-2">
			<div
				class="flex flex-wrap items-center gap-1.5"
				role="group"
				aria-label={i18n.t('screen.invite.routeGroup')}
			>
				<button
					type="button"
					class="inline-flex min-h-10 items-center rounded-full border px-3 text-xs font-semibold transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none motion-reduce:transition-none {activeRoute ===
					'lan'
						? 'border-fuchsia-400/40 bg-fuchsia-500/20 text-white'
						: 'border-white/10 bg-white/[0.05] text-white/65'}"
					aria-pressed={activeRoute === 'lan' ? 'true' : 'false'}
					disabled={!controller.invite}
					onclick={() => setRoute('lan')}
				>
					{i18n.t('screen.invite.routeLan')}
				</button>
				<button
					type="button"
					class="inline-flex min-h-10 items-center rounded-full border px-3 text-xs font-semibold transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-40 motion-reduce:transition-none {activeRoute ===
					'tunnel'
						? 'border-fuchsia-400/40 bg-fuchsia-500/20 text-white'
						: 'border-white/10 bg-white/[0.05] text-white/65'}"
					aria-pressed={activeRoute === 'tunnel' ? 'true' : 'false'}
					disabled={!controller.invite || !tunnelAvailable}
					onclick={() => setRoute('tunnel')}
				>
					{i18n.t('screen.invite.routeTunnel')}
				</button>
			</div>
			<p class="text-xs text-white/50">{routeHint}</p>
			<div class="flex flex-wrap gap-2">
				<button
					type="button"
					class="inline-flex min-h-10 items-center gap-1.5 rounded-full border border-white/10 bg-white/[0.05] px-3 text-xs font-semibold text-white/80 transition hover:bg-white/[0.09] focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-40 motion-reduce:transition-none"
					disabled={!selectedUrl}
					onclick={() => void copyLink()}
				>
					<Copy class="h-4 w-4" aria-hidden="true" />
					{i18n.t('screen.invite.copy')}
				</button>
				<button
					type="button"
					class="inline-flex min-h-10 items-center gap-1.5 rounded-full border border-white/10 bg-white/[0.05] px-3 text-xs font-semibold text-white/80 transition hover:bg-white/[0.09] focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-40 motion-reduce:transition-none"
					disabled={!selectedUrl}
					onclick={() => void shareLink()}
				>
					<Share2 class="h-4 w-4" aria-hidden="true" />
					{i18n.t('screen.invite.share')}
				</button>
			</div>
			<p class="min-h-4 text-xs text-emerald-200" role="status" aria-live="polite">{feedback}</p>
		</div>
	</div>
</Surface>
