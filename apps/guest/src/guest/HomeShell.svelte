<script lang="ts">
	import {
		AppHeader,
		BottomNav,
		ConfirmDialog,
		useI18n,
		type BottomNavItem
	} from '@party-player/ui';
	import type { GuestController } from '../lib/guest-state.svelte';
	import MiniPlayer from './MiniPlayer.svelte';
	import NowPlayingSheet from './NowPlayingSheet.svelte';
	import QueueTab from './QueueTab.svelte';
	import RelayConsent from './RelayConsent.svelte';
	import RoomTab from './RoomTab.svelte';
	import SearchTab from './SearchTab.svelte';
	import SkipNotice from './SkipNotice.svelte';

	let { controller }: { controller: GuestController } = $props();
	const i18n = useI18n();

	let activeTab = $state('search');
	let sheetOpen = $state(false);
	let leaveOpen = $state(false);
	let overlayHistory = $state<'sheet' | 'leave' | null>(null);

	const navItems = $derived<BottomNavItem[]>([
		{ id: 'search', label: i18n.t('guest.tabs.search'), icon: 'search' },
		{
			id: 'queue',
			label: i18n.t('guest.tabs.queue'),
			icon: 'queue',
			badge: controller.queueCount > 0 ? controller.queueCount : null
		},
		{ id: 'room', label: i18n.t('guest.tabs.room'), icon: 'room' }
	]);

	function pushOverlay(kind: 'sheet' | 'leave') {
		try {
			history.pushState(
				{ ppOverlay: kind === 'sheet' ? 'now-playing' : 'leave' },
				'',
				location.href
			);
			overlayHistory = kind;
		} catch {
			overlayHistory = null;
		}
	}

	function consumeOverlayHistory(kind: 'sheet' | 'leave') {
		if (overlayHistory !== kind) return;
		overlayHistory = null;
		try {
			if (history.state && history.state.ppOverlay) history.back();
		} catch {
			// History can be restricted in embedded WebViews; closing still works.
		}
	}

	function openSheet() {
		if (sheetOpen || leaveOpen || !controller.currentPlayback) return;
		sheetOpen = true;
		pushOverlay('sheet');
	}

	function handleSheetClose() {
		sheetOpen = false;
		consumeOverlayHistory('sheet');
	}

	function openLeave() {
		if (sheetOpen || leaveOpen) return;
		leaveOpen = true;
		pushOverlay('leave');
	}

	function cancelLeave() {
		leaveOpen = false;
		consumeOverlayHistory('leave');
	}

	async function confirmLeave() {
		leaveOpen = false;
		consumeOverlayHistory('leave');
		await controller.confirmLeave();
	}

	function handlePopState() {
		if (sheetOpen) {
			sheetOpen = false;
			overlayHistory = null;
		} else if (leaveOpen) {
			leaveOpen = false;
			overlayHistory = null;
		} else {
			overlayHistory = null;
		}
	}
</script>

<svelte:window onpopstate={handlePopState} />

<div class="fixed inset-0 flex flex-col overflow-hidden bg-ink-950">
	<AppHeader partyName={controller.partyName} connection={controller.connection} />
	<SkipNotice {controller} />
	<main id="main" class="min-h-0 flex-1 overflow-y-auto px-3 pt-3 pb-4">
		<div class="mx-auto w-full max-w-3xl">
			{#if controller.isMember && controller.relay.shouldShow}
				<div class="mb-3">
					<RelayConsent {controller} />
				</div>
			{/if}
			{#if activeTab === 'search'}
				<SearchTab {controller} />
			{:else if activeTab === 'queue'}
				<QueueTab {controller} onSearch={() => (activeTab = 'search')} />
			{:else}
				<RoomTab {controller} onLeave={openLeave} />
			{/if}
		</div>
	</main>
	<div class="sticky bottom-0 z-40">
		{#if controller.currentPlayback}
			<div class="pp-safe-x mx-auto w-full max-w-3xl pb-1.5">
				<MiniPlayer {controller} onOpen={openSheet} />
			</div>
		{/if}
		<BottomNav items={navItems} bind:value={activeTab} label={i18n.t('ui.tabsLabel')} />
	</div>
	<NowPlayingSheet {controller} bind:open={sheetOpen} onClose={handleSheetClose} />
	<ConfirmDialog
		bind:open={leaveOpen}
		title={i18n.t('guest.room.leaveConfirmTitle')}
		message={i18n.t('guest.room.leaveConfirmMessage')}
		confirmLabel={i18n.t('guest.room.leaveConfirmAction')}
		cancelLabel={i18n.t('common.cancel')}
		tone="danger"
		onConfirm={() => void confirmLeave()}
		onCancel={cancelLeave}
	/>
</div>
