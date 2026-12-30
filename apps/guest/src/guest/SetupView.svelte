<script lang="ts">
	import { CircleAlert, Disc3 } from '@lucide/svelte';
	import { Surface, useI18n } from '@party-player/ui';
	import type { GuestController } from '../lib/guest-state.svelte';

	let { controller }: { controller: GuestController } = $props();
	const i18n = useI18n();
</script>

<main
	class="pp-safe-top pp-safe-bottom pp-safe-x mx-auto flex min-h-[100dvh] max-w-lg flex-col items-center justify-center gap-5"
>
	<div class="brand-mark" aria-hidden="true">
		<Disc3 class="h-6 w-6" />
	</div>
	<h1 class="text-center text-2xl font-black tracking-tight text-white">
		{i18n.t('common.appName')}
	</h1>
	<Surface class="w-full p-6 text-center" tone="panel">
		{#if controller.setupIsError}
			<div
				class="mx-auto mb-3 flex h-11 w-11 items-center justify-center rounded-2xl bg-rose-500/15 text-rose-200"
			>
				<CircleAlert class="h-5 w-5" aria-hidden="true" />
			</div>
		{/if}
		<h2 class="text-lg font-semibold text-white">{controller.setupTitle}</h2>
		<p class="mt-2 text-sm text-white/60">{controller.setupMessage}</p>
		{#if !controller.sessionReady && controller.connection === 'offline'}
			<button
				type="button"
				class="bg-accent-gradient mt-5 inline-flex min-h-11 items-center justify-center rounded-full px-4 text-sm font-semibold text-white shadow-accent focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
				onclick={() => void controller.start()}
			>
				{i18n.t('common.retry')}
			</button>
		{/if}
	</Surface>
</main>
