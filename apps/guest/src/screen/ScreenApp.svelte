<script lang="ts">
	import { onMount } from 'svelte';
	import { NowPlayingDeck, Surface, provideI18n, useI18n } from '@party-player/ui';
	import { createScreenController } from '../lib/screen-state.svelte';
	import UpdatePrompt from '../lib/UpdatePrompt.svelte';
	import ScreenHud from './ScreenHud.svelte';
	import ScreenInvite from './ScreenInvite.svelte';
	import ScreenLyrics from './ScreenLyrics.svelte';
	import ScreenQueue from './ScreenQueue.svelte';

	const i18n = provideI18n();
	const controller = createScreenController(i18n);

	let fullscreen = $state(false);
	let cursorIdle = $state(false);
	let cursorTimer: ReturnType<typeof setTimeout> | null = null;

	const current = $derived(controller.snapshot?.current_playback ?? null);
	const queue = $derived(controller.snapshot?.pending_proposals ?? []);
	const onlineCount = $derived(controller.presence.filter((entry) => entry.online).length);
	const hostBadge = $derived.by(() => {
		if (!current) return null;
		const hostLabel = controller.snapshot?.host_label?.trim() || i18n.t('common.host');
		if (current.participant === 'host') return hostLabel;
		const member = controller.snapshot?.members.find(
			(entry) => entry.participant === current.participant
		);
		return member?.is_host ? hostLabel : null;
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
		};
	});
</script>

{#if controller.hasError}
	<main class="pp-dvh flex items-center justify-center bg-ink-950 p-4 text-white">
		<Surface tone="panel" class="w-full max-w-lg p-6 text-center" role="alert">
			<h1 class="text-xl font-bold text-white">{controller.errorTitle}</h1>
			<p class="mt-2 text-sm text-white/65">{controller.errorMessage}</p>
		</Surface>
	</main>
{:else}
	<div
		class="pp-dvh-screen flex flex-col overflow-hidden bg-ink-950 text-white {cursorIdle
			? 'pp-cursor-idle'
			: ''}"
	>
		<ScreenHud {controller} {fullscreen} onToggleFullscreen={toggleFullscreen} />
		<main
			class="pp-safe-x grid min-h-0 flex-1 grid-cols-1 gap-4 overflow-y-auto p-3 lg:grid-cols-[minmax(0,1.75fr)_minmax(340px,1fr)] lg:overflow-hidden"
		>
			<section class="min-w-0 lg:col-start-1 lg:row-start-1 lg:overflow-y-auto">
				{#if current}
					<NowPlayingDeck
						variant="screen"
						playback={current}
						status={controller.playback}
						position={controller.currentPosition()}
						duration={controller.playback?.duration_secs ?? null}
						progress={controller.currentProgress()}
						peaks={controller.currentWaveformPeaks}
						likeCount={current.like_count}
						{hostBadge}
					/>
				{:else}
					<Surface tone="panel" class="p-6 text-center" aria-label={i18n.t('screen.hero.title')}>
						{#if queue[0]}
							<p class="text-[11px] font-semibold tracking-[0.18em] text-fuchsia-200/80 uppercase">
								{i18n.t('screen.hero.smartMixEyebrow')}
							</p>
							<h2 class="mt-2 text-2xl font-black tracking-tight text-white lg:text-4xl">
								{i18n.t('screen.hero.idleNext')}
							</h2>
							<p class="mt-3 text-sm text-white/60 lg:text-base">
								{i18n.t('screen.hero.idleNextDetail', {
									title: queue[0].title?.trim() || i18n.t('common.untitled'),
									name: queue[0].display_name?.trim() || i18n.t('common.guest')
								})}
							</p>
						{:else}
							<p class="text-[11px] font-semibold tracking-[0.18em] text-white/40 uppercase">
								{i18n.t('screen.hero.emptyEyebrow')}
							</p>
							<h2 class="mt-2 text-2xl font-black tracking-tight text-white lg:text-4xl">
								{i18n.t('screen.hero.emptyTitle')}
							</h2>
							<p class="mt-3 text-sm text-white/60 lg:text-base">
								{i18n.t('screen.hero.emptyText')}
							</p>
						{/if}
					</Surface>
				{/if}
			</section>

			<section class="min-w-0 lg:col-start-2 lg:row-start-1 lg:overflow-y-auto">
				<ScreenLyrics {controller} />
			</section>

			<section class="min-w-0 lg:col-start-2 lg:row-start-2 lg:overflow-y-auto">
				<ScreenInvite {controller} />
			</section>

			<section class="min-w-0 lg:col-start-1 lg:row-start-2 lg:overflow-y-auto">
				<ScreenQueue {controller} />
			</section>
		</main>
		<footer
			class="pp-safe-bottom pp-safe-x flex flex-wrap items-center justify-between gap-2 border-t border-white/[0.06] px-4 pt-2 text-[11px] text-white/45"
		>
			<span>{i18n.t('screen.presence.online', { count: onlineCount })}</span>
			<span role="status" aria-live="polite">
				{controller.connection === 'live'
					? i18n.t('screen.header.readOnly')
					: i18n.t('screen.header.reconnectingFooter')}
			</span>
		</footer>
		<UpdatePrompt
			open={controller.updateAvailable}
			onRefresh={() => controller.applyUpdate()}
			onLater={() => controller.dismissUpdate()}
		/>
	</div>
{/if}
