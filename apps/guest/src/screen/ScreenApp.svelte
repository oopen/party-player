<script lang="ts">
	import { onMount } from 'svelte';
	import { Surface, provideI18n, useI18n } from '@party-player/ui';
	import { createScreenController } from '../lib/screen-state.svelte';
	import UpdatePrompt from '../lib/UpdatePrompt.svelte';
	import ScreenHero from './ScreenHero.svelte';
	import ScreenHud from './ScreenHud.svelte';
	import ScreenInvite from './ScreenInvite.svelte';
	import ScreenLyrics from './ScreenLyrics.svelte';
	import ScreenQueue from './ScreenQueue.svelte';
	import './screen.css';

	const i18n = provideI18n();
	const controller = createScreenController(i18n);

	let fullscreen = $state(false);
	let cursorIdle = $state(false);
	let cursorTimer: ReturnType<typeof setTimeout> | null = null;
	let skipAlert = $state<{
		key: string;
		label: string;
		yes: number;
		needed: number;
		cast: number;
		eligible: number;
	} | null>(null);
	let skipAlertTimer: ReturnType<typeof setTimeout> | null = null;
	let lastSkipKey = '';

	const openSkip = $derived.by(() => {
		const candidate = controller.snapshot?.skip;
		if (!candidate?.open) return null;
		const current = controller.snapshot?.current_playback;
		if (
			current &&
			candidate.playback_id &&
			current.playback_id &&
			candidate.playback_id !== current.playback_id
		) {
			return null;
		}
		return candidate;
	});

	$effect(() => {
		const skip = openSkip;
		if (!skip) {
			lastSkipKey = '';
			return;
		}
		const key = `${skip.playback_id}:${skip.requested_by ?? ''}:${skip.requested_by_name ?? ''}`;
		if (key === lastSkipKey) return;
		lastSkipKey = key;
		const requester = skip.requested_by_name?.trim();
		skipAlert = {
			key,
			label: requester
				? i18n.t('skip.noticeText', { name: requester })
				: i18n.t('screen.hero.skipOpen'),
			yes: skip.yes_votes,
			needed: Math.max(0, Math.floor(skip.eligible_voters / 2)) + 1,
			cast: skip.votes_cast,
			eligible: skip.eligible_voters
		};
		if (skipAlertTimer) clearTimeout(skipAlertTimer);
		skipAlertTimer = setTimeout(() => {
			skipAlert = null;
			skipAlertTimer = null;
		}, 8000);
	});

	async function toggleFullscreen() {
		try {
			if (document.fullscreenElement) {
				await document.exitFullscreen();
			} else if (typeof document.documentElement.requestFullscreen === 'function') {
				await document.documentElement.requestFullscreen();
			}
		} catch {
			// Fullscreen can be denied by the browser or window manager.
		}
	}

	function wakeCursor() {
		cursorIdle = false;
		if (cursorTimer) clearTimeout(cursorTimer);
		cursorTimer = setTimeout(() => {
			cursorTimer = null;
			cursorIdle = true;
		}, 2600);
	}

	onMount(() => {
		controller.initPwa();
		const detach = controller.attachWindowListeners();
		void controller.start();
		const onFullscreenChange = () => {
			fullscreen = Boolean(document.fullscreenElement);
		};
		const onKeydown = (event: KeyboardEvent) => {
			if (event.key === 'f' || event.key === 'F') {
				const target = event.target as HTMLElement | null;
				if (target && ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName)) return;
				event.preventDefault();
				void toggleFullscreen();
			}
		};
		document.addEventListener('fullscreenchange', onFullscreenChange);
		document.addEventListener('keydown', onKeydown);
		window.addEventListener('mousemove', wakeCursor, { passive: true });
		window.addEventListener('mousedown', wakeCursor, { passive: true });
		window.addEventListener('touchstart', wakeCursor, { passive: true });
		wakeCursor();
		return () => {
			detach();
			controller.dispose();
			document.removeEventListener('fullscreenchange', onFullscreenChange);
			document.removeEventListener('keydown', onKeydown);
			window.removeEventListener('mousemove', wakeCursor);
			window.removeEventListener('mousedown', wakeCursor);
			window.removeEventListener('touchstart', wakeCursor);
			if (cursorTimer) clearTimeout(cursorTimer);
			if (skipAlertTimer) clearTimeout(skipAlertTimer);
		};
	});
</script>

{#if controller.hasError}
	<main class="pp-screen-error">
		<Surface tone="panel" class="max-w-lg p-6 text-center" role="alert">
			<h1 class="text-xl font-bold text-white">{controller.errorTitle}</h1>
			<p class="mt-2 text-sm text-white/65">{controller.errorMessage}</p>
		</Surface>
	</main>
{:else}
	<div class="pp-screen {cursorIdle ? 'pp-cursor-idle' : ''}">
		{#if skipAlert}
			<div class="skip-alert" role="status" aria-live="assertive">
				<span class="skip-alert-title">{skipAlert.label}</span>
				<span class="sep" aria-hidden="true">·</span>
				<span class="mono">
					{i18n.t('screen.hero.skipYes', { yes: skipAlert.yes, needed: skipAlert.needed })}
				</span>
				<span class="sep" aria-hidden="true">·</span>
				<span class="mono">
					{i18n.t('screen.hero.skipVoted', {
						cast: skipAlert.cast,
						eligible: skipAlert.eligible
					})}
				</span>
			</div>
		{/if}
		<ScreenHud {controller} {fullscreen} onToggleFullscreen={toggleFullscreen} />
		<main>
			<ScreenHero {controller} />
			<ScreenLyrics {controller} />
			<ScreenInvite {controller} />
			<ScreenQueue {controller} />
		</main>
		<footer>
			<span>{i18n.t('screen.footer.tagline')}</span>
			{#if controller.connection !== 'live'}
				<span role="status" aria-live="polite">
					{i18n.t('screen.header.reconnectingFooter')}
				</span>
			{/if}
		</footer>
		<UpdatePrompt
			open={controller.updateAvailable}
			onRefresh={() => controller.applyUpdate()}
			onLater={() => controller.dismissUpdate()}
		/>
	</div>
{/if}
