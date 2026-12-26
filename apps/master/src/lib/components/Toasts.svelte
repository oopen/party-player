<script lang="ts">
	import { fly } from 'svelte/transition';
	import { CircleAlert, CircleCheck, Info, TriangleExclamationPoint, X } from '@lucide/svelte';
	import { toasts, type ToastTone } from '../toast.svelte';

	const TONE_STYLES: Record<ToastTone, { icon: string; wrap: string }> = {
		info: {
			icon: 'bg-violet-500/15 text-violet-200',
			wrap: 'border-white/10'
		},
		success: {
			icon: 'bg-emerald-500/15 text-emerald-200',
			wrap: 'border-emerald-400/20'
		},
		warning: {
			icon: 'bg-amber-500/15 text-amber-200',
			wrap: 'border-amber-400/20'
		},
		error: {
			icon: 'bg-rose-500/15 text-rose-200',
			wrap: 'border-rose-400/25'
		}
	};
</script>

<div
	class="pointer-events-none fixed inset-x-4 bottom-[calc(4.75rem+env(safe-area-inset-bottom))] z-[80] flex flex-col items-stretch gap-2.5 sm:inset-x-auto sm:right-6 sm:bottom-6 sm:w-[380px]"
	aria-live="polite"
	aria-atomic="false"
>
	{#each toasts.items as toast (toast.id)}
		<div
			class="pointer-events-auto flex w-full items-start gap-3 rounded-2xl border bg-[#15111f]/95 p-3.5 pr-2.5 shadow-[0_24px_60px_-20px_rgba(0,0,0,0.9)] {TONE_STYLES[
				toast.tone
			].wrap}"
			role={toast.tone === 'error' ? 'alert' : 'status'}
			transition:fly={{ y: 18, duration: 240, opacity: 0.2 }}
		>
			<span
				class="mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-full {TONE_STYLES[
					toast.tone
				].icon}"
			>
				{#if toast.tone === 'error'}
					<CircleAlert class="h-4 w-4" />
				{:else if toast.tone === 'success'}
					<CircleCheck class="h-4 w-4" />
				{:else if toast.tone === 'warning'}
					<TriangleExclamationPoint class="h-4 w-4" />
				{:else}
					<Info class="h-4 w-4" />
				{/if}
			</span>
			<div class="min-w-0 flex-1 pt-0.5">
				<p class="text-sm leading-snug font-semibold text-white">{toast.title}</p>
				{#if toast.detail}
					<p class="mt-1 text-xs leading-relaxed [overflow-wrap:anywhere] text-white/55">
						{toast.detail}
					</p>
				{/if}
			</div>
			<button
				type="button"
				class="flex h-7 w-7 shrink-0 items-center justify-center rounded-full text-white/40 transition hover:bg-white/[0.08] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
				onclick={() => toasts.dismiss(toast.id)}
				aria-label="Dismiss notification"
				title="Dismiss"
			>
				<X class="h-3.5 w-3.5" />
			</button>
		</div>
	{/each}
</div>
