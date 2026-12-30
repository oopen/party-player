<script lang="ts">
	import { Copy, Globe, Share2, Wifi } from '@lucide/svelte';
	import { useI18n } from '@party-player/ui';
	import type { ScreenController } from '../lib/screen-state.svelte';
	import { formatQrDataUri } from '../lib/qr';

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
	const qrSrc = $derived(qrData || (controller.invite && activeRoute === 'lan' ? '/api/qr' : ''));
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

<section class="panel invite-panel" aria-label={i18n.t('screen.invite.title')}>
	<div class="invite-body">
		<div class="qr-frame" id="qr-frame">
			{#if qrSrc}
				<img src={qrSrc} alt={i18n.t('screen.invite.qrAlt')} />
			{:else}
				<span class="qr-placeholder">
					{controller.invite
						? i18n.t('screen.invite.unavailable')
						: i18n.t('screen.invite.loadingQr')}
				</span>
			{/if}
		</div>
		<div class="invite-copy">
			<div class="invite-head">
				<div>
					<p class="eyebrow">{i18n.t('screen.invite.eyebrow')}</p>
					<h2>{i18n.t('screen.invite.title')}</h2>
				</div>
				<span class="count-pill">{statusLabel}</span>
			</div>
			<p class="invite-caption">{i18n.t('screen.invite.caption')}</p>
			<div class="invite-controls">
				<div class="route-toggle" role="group" aria-label={i18n.t('screen.invite.routeGroup')}>
					<button
						id="route-lan"
						type="button"
						class="route-btn {activeRoute === 'lan' ? 'is-active' : ''}"
						aria-pressed={activeRoute === 'lan' ? 'true' : 'false'}
						disabled={!controller.invite}
						onclick={() => setRoute('lan')}
					>
						<Wifi aria-hidden="true" />
						{i18n.t('screen.invite.routeLan')}
					</button>
					<button
						id="route-tunnel"
						type="button"
						class="route-btn {activeRoute === 'tunnel' ? 'is-active' : ''}"
						aria-pressed={activeRoute === 'tunnel' ? 'true' : 'false'}
						disabled={!controller.invite || !tunnelAvailable}
						onclick={() => setRoute('tunnel')}
					>
						<Globe aria-hidden="true" />
						{i18n.t('screen.invite.routeTunnel')}
					</button>
				</div>
				<p class="route-hint">{routeHint}</p>
				<div class="invite-actions">
					<button
						id="copy-invite-btn"
						type="button"
						class="action-btn is-primary"
						disabled={!selectedUrl}
						onclick={() => void copyLink()}
					>
						<Copy aria-hidden="true" />
						{i18n.t('screen.invite.copy')}
					</button>
					<button
						id="share-invite-btn"
						type="button"
						class="action-btn"
						disabled={!selectedUrl}
						onclick={() => void shareLink()}
					>
						<Share2 aria-hidden="true" />
						{i18n.t('screen.invite.share')}
					</button>
				</div>
			</div>
			<p class="invite-feedback" role="status" aria-live="polite">{feedback}</p>
		</div>
	</div>
</section>
