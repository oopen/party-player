<script lang="ts">
	import { CircleAlert, CircleCheck, Info, TriangleExclamationPoint, X } from '@lucide/svelte';
	import type { ToastStore } from '../stores/toast.svelte';
	import { useI18n } from '../i18n/svelte.svelte';

	type Props = {
		store: ToastStore;
		label?: string;
	};

	let { store, label }: Props = $props();
	const i18n = useI18n();
	const regionLabel = $derived(label ?? i18n.t('ui.toastRegion'));
	const icons = {
		info: Info,
		success: CircleCheck,
		warning: TriangleExclamationPoint,
		error: CircleAlert
	} as const;
	const tones = {
		info: 'border-sky-400/25 text-sky-200',
		success: 'border-emerald-400/25 text-emerald-200',
		warning: 'border-amber-400/25 text-amber-200',
		error: 'border-rose-400/25 text-rose-200'
	} as const;
</script>

<div
	class="pointer-events-none fixed inset-x-0 top-0 z-[80] flex justify-center px-3 pt-[max(0.75rem,var(--pp-safe-top))]"
	role="region"
	aria-label={regionLabel}
>
	<div class="flex w-full max-w-md flex-col gap-2" aria-live="polite" aria-atomic="false">
		{#each store.items as item (item.id)}
			{@const Icon = icons[item.tone]}
			<div
				role={item.tone === 'error' ? 'alert' : 'status'}
				class="pointer-events-auto flex items-start gap-2.5 rounded-2xl border bg-ink-900 px-3 py-2.5 shadow-panel {tones[
					item.tone
				]}"
			>
				<span class="mt-0.5 shrink-0">
					<Icon class="h-4 w-4" aria-hidden="true" />
				</span>
				<div class="min-w-0 flex-1">
					<p class="text-sm font-semibold text-white">{item.title}</p>
					{#if item.detail}
						<p class="mt-0.5 text-xs text-white/65">{item.detail}</p>
					{/if}
				</div>
				<button
					type="button"
					class="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-full text-white/60 hover:bg-white/[0.08] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
					aria-label={i18n.t('common.dismiss')}
					onclick={() => store.dismiss(item.id)}
				>
					<X class="h-4 w-4" aria-hidden="true" />
				</button>
			</div>
		{/each}
	</div>
</div>
