<script lang="ts">
	import { Clock3 } from '@lucide/svelte';
	import { AppHeader, Surface, useI18n } from '@party-player/ui';
	import type { GuestController } from '../lib/guest-state.svelte';

	let { controller }: { controller: GuestController } = $props();
	const i18n = useI18n();
	const pendingName = $derived(controller.pendingJoinName || controller.nickname.trim());
</script>

<div class="pp-dvh flex flex-col bg-ink-950">
	<AppHeader partyName={controller.partyName} connection={controller.connection} />
	<main class="pp-safe-x mx-auto flex w-full max-w-lg flex-1 items-center justify-center py-6">
		<Surface class="w-full p-6 text-center" tone="panel">
			<div
				class="mx-auto mb-3 flex h-12 w-12 items-center justify-center rounded-2xl bg-amber-500/15 text-amber-200"
			>
				<Clock3 class="h-6 w-6" aria-hidden="true" />
			</div>
			<h1 class="text-xl font-bold text-white">{i18n.t('guest.join.pendingTitle')}</h1>
			{#if pendingName}
				<p class="mt-2 text-sm text-white/70">
					{i18n.t('guest.join.pendingAs', { name: pendingName })}
				</p>
			{/if}
			<p class="mt-2 text-sm text-white/55">{i18n.t('guest.join.pendingText')}</p>
		</Surface>
	</main>
</div>
