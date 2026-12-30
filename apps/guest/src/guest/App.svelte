<script lang="ts">
	import { onMount } from 'svelte';
	import { provideI18n, ToastRegion } from '@party-player/ui';
	import { createGuestController } from '../lib/guest-state.svelte';
	import UpdatePrompt from '../lib/UpdatePrompt.svelte';
	import JoinView from './JoinView.svelte';
	import PendingView from './PendingView.svelte';
	import SetupView from './SetupView.svelte';
	import HomeShell from './HomeShell.svelte';

	const i18n = provideI18n();
	const controller = createGuestController(i18n);

	onMount(() => {
		controller.initPwa();
		const detach = controller.attachWindowListeners();
		void controller.start();
		return () => {
			detach();
			controller.dispose();
		};
	});
</script>

<div class="pp-dvh bg-ink-950 text-white">
	{#if controller.view === 'setup'}
		<SetupView {controller} />
	{:else if controller.view === 'join'}
		<JoinView {controller} />
	{:else if controller.view === 'pending'}
		<PendingView {controller} />
	{:else}
		<HomeShell {controller} />
	{/if}
	<UpdatePrompt
		open={controller.updateAvailable}
		onRefresh={() => controller.applyUpdate()}
		onLater={() => controller.dismissUpdate()}
	/>
	<ToastRegion store={controller.toasts} label={i18n.t('ui.toastRegion')} />
</div>
