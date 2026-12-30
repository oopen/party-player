<script lang="ts">
	import { Maximize, Minimize } from '@lucide/svelte';
	import { Spinner, useI18n } from '@party-player/ui';
	import type { ScreenController } from '../lib/screen-state.svelte';

	type Props = {
		controller: ScreenController;
		fullscreen: boolean;
		onToggleFullscreen: () => void;
	};

	let { controller, fullscreen, onToggleFullscreen }: Props = $props();
	const i18n = useI18n();

	const connectionLabel = $derived(
		controller.connection === 'live'
			? i18n.t('screen.header.live')
			: i18n.t('screen.header.reconnecting')
	);
</script>

<header>
	<div class="brand">
		<div class="brand-mark" aria-hidden="true">
			<svg viewBox="0 0 1024 1024" width="100%" height="100%" focusable="false">
				<defs>
					<linearGradient id="ppScreenLogoBg" x1="0" y1="0" x2="1" y2="1">
						<stop offset="0" stop-color="#4C1D95" />
						<stop offset="0.35" stop-color="#7C3AED" />
						<stop offset="0.68" stop-color="#DB2777" />
						<stop offset="1" stop-color="#FB923C" />
					</linearGradient>
					<radialGradient id="ppScreenLogoGlow" cx="0.75" cy="0.15" r="0.8">
						<stop offset="0" stop-color="#FDE68A" stop-opacity="0.28" />
						<stop offset="0.5" stop-color="#FFFFFF" stop-opacity="0.05" />
						<stop offset="1" stop-color="#FFFFFF" stop-opacity="0" />
					</radialGradient>
					<radialGradient id="ppScreenLogoVinyl" cx="0.38" cy="0.32" r="0.78">
						<stop offset="0" stop-color="#241A44" />
						<stop offset="0.6" stop-color="#120C26" />
						<stop offset="1" stop-color="#080413" />
					</radialGradient>
					<linearGradient id="ppScreenLogoLabel" x1="0" y1="0" x2="1" y2="1">
						<stop offset="0" stop-color="#FDE68A" />
						<stop offset="0.55" stop-color="#FB923C" />
						<stop offset="1" stop-color="#F0ABFC" />
					</linearGradient>
				</defs>
				<rect width="1024" height="1024" rx="228" fill="url(#ppScreenLogoBg)" />
				<rect
					x="26"
					y="26"
					width="972"
					height="972"
					rx="204"
					fill="none"
					stroke="#FFFFFF"
					stroke-opacity="0.18"
					stroke-width="8"
				/>
				<rect width="1024" height="1024" rx="228" fill="url(#ppScreenLogoGlow)" />
				<circle
					cx="512"
					cy="512"
					r="384"
					fill="none"
					stroke="#FFFFFF"
					stroke-opacity="0.20"
					stroke-width="10"
				/>
				<path
					d="M 260.07 222.19 A 384 384 0 0 1 763.93 222.19"
					fill="none"
					stroke="#C4B5FD"
					stroke-width="14"
					stroke-linecap="round"
					opacity="0.95"
				/>
				<path
					d="M 888.94 438.73 A 384 384 0 0 1 637.02 875.08"
					fill="none"
					stroke="#FDBA74"
					stroke-width="14"
					stroke-linecap="round"
					opacity="0.95"
				/>
				<path
					d="M 386.98 875.08 A 384 384 0 0 1 135.06 438.73"
					fill="none"
					stroke="#F9A8D4"
					stroke-width="14"
					stroke-linecap="round"
					opacity="0.95"
				/>
				<circle
					cx="512"
					cy="512"
					r="268"
					fill="url(#ppScreenLogoVinyl)"
					stroke="#FFFFFF"
					stroke-opacity="0.26"
					stroke-width="10"
				/>
				<circle
					cx="512"
					cy="512"
					r="222"
					fill="none"
					stroke="#FFFFFF"
					stroke-opacity="0.10"
					stroke-width="8"
				/>
				<circle
					cx="512"
					cy="512"
					r="176"
					fill="none"
					stroke="#FFFFFF"
					stroke-opacity="0.13"
					stroke-width="8"
				/>
				<circle
					cx="512"
					cy="512"
					r="130"
					fill="none"
					stroke="#FFFFFF"
					stroke-opacity="0.17"
					stroke-width="8"
				/>
				<path
					d="M 260.16 420.34 A 268 268 0 0 1 612.39 263.51"
					fill="none"
					stroke="#FFFFFF"
					stroke-opacity="0.32"
					stroke-width="12"
					stroke-linecap="round"
				/>
				<circle
					cx="512"
					cy="512"
					r="78"
					fill="url(#ppScreenLogoLabel)"
					stroke="#FFFFFF"
					stroke-opacity="0.45"
					stroke-width="6"
				/>
				<path
					d="M494 480 Q494 472 502 476 L556 503 Q564 508 556 513 L502 540 Q494 544 494 536 Z"
					fill="#2A145F"
				/>
				<g>
					<circle
						cx="512"
						cy="128"
						r="62"
						fill="#6D28D9"
						stroke="#FFF7ED"
						stroke-opacity="0.92"
						stroke-width="8"
					/>
					<g fill="#FFF7ED">
						<circle cx="512" cy="104.72" r="18.6" />
						<path
							d="M 481 169.2 L 481 150.6 C 481 138.2 493.4 132 512 132 C 530.6 132 543 138.2 543 150.6 L 543 169.2 Z"
						/>
					</g>
				</g>
				<g>
					<circle
						cx="844.55"
						cy="704"
						r="62"
						fill="#DB2777"
						stroke="#FFF7ED"
						stroke-opacity="0.92"
						stroke-width="8"
					/>
					<g fill="#FFF7ED">
						<circle cx="844.55" cy="680.72" r="18.6" />
						<path
							d="M 813.55 745.2 L 813.55 726.6 C 813.55 714.2 825.95 708 844.55 708 C 863.15 708 875.55 714.2 875.55 726.6 L 875.55 745.2 Z"
						/>
					</g>
				</g>
				<g>
					<circle
						cx="179.45"
						cy="704"
						r="62"
						fill="#EA580C"
						stroke="#FFF7ED"
						stroke-opacity="0.92"
						stroke-width="8"
					/>
					<g fill="#FFF7ED">
						<circle cx="179.45" cy="680.72" r="18.6" />
						<path
							d="M 148.45 745.2 L 148.45 726.6 C 148.45 714.2 160.85 708 179.45 708 C 198.05 708 210.45 714.2 210.45 726.6 L 210.45 745.2 Z"
						/>
					</g>
				</g>
			</svg>
		</div>
		<div class="min-w-0">
			<p class="eyebrow">{i18n.t('screen.header.brand')}</p>
			<h1 title={controller.partyName}>{controller.partyName}</h1>
		</div>
	</div>
	<div class="pills">
		<span
			class={controller.connection === 'live' ? 'pill pill-live' : 'pill pill-warn'}
			role="status"
			aria-live="polite"
		>
			{#if controller.connection === 'live'}
				<span class="dot dot-live" aria-hidden="true"></span>
			{:else}
				<Spinner size="sm" label="" />
			{/if}
			<span>{connectionLabel}</span>
		</span>
		<button
			type="button"
			class="pill pill-button"
			aria-pressed={fullscreen ? 'true' : 'false'}
			onclick={onToggleFullscreen}
		>
			{#if fullscreen}
				<Minimize class="h-4 w-4" aria-hidden="true" />
			{:else}
				<Maximize class="h-4 w-4" aria-hidden="true" />
			{/if}
			<span>
				{fullscreen ? i18n.t('screen.header.exitFullscreen') : i18n.t('screen.header.fullscreen')}
			</span>
		</button>
	</div>
</header>
