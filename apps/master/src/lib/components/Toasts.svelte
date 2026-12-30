<script lang="ts">
	import { fly } from 'svelte/transition';
	import { CircleAlert, CircleCheck, Info, TriangleExclamationPoint, X } from '@lucide/svelte';
	import { toasts, type ToastTone } from '../toast.svelte';

	const reducedMotion =
		typeof window !== 'undefined' &&
		window.matchMedia?.('(prefers-reduced-motion: reduce)').matches === true;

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
	class="pointer-events-none fixed inset-x-0 top-0 z-[80] flex flex-col items-center gap-1.5 px-3 sm:gap-2 sm:px-4"
	style="padding-top: calc(env(safe-area-inset-top) + 0.625rem);"
	aria-live="polite"
	aria-atomic="false"
>
	{#each toasts.items as toast, index (toast.id)}
		<div
			class="pointer-events-auto flex w-full max-w-[22rem] items-center gap-2 rounded-xl border bg-[#15111f]/95 py-2 pr-1.5 pl-2.5 shadow-[0_14px_36px_-18px_rgba(0,0,0,0.9)] backdrop-blur-xl sm:max-w-[24rem] {TONE_STYLES[
				toast.tone
			].wrap} {index < toasts.items.length - 2 ? 'max-sm:hidden' : ''}"
			role={toast.tone === 'error' ? 'alert' : 'status'}
			transition:fly={{
				y: reducedMotion ? 0 : -10,
				duration: reducedMotion ? 0 : 200,
				opacity: 0.2
			}}
		>
			<span
				class="flex h-5 w-5 shrink-0 items-center justify-center rounded-full {TONE_STYLES[
					toast.tone
				].icon}"
			>
				{#if toast.tone === 'error'}
					<CircleAlert class="h-3 w-3" />
				{:else if toast.tone === 'success'}
					<CircleCheck class="h-3 w-3" />
				{:else if toast.tone === 'warning'}
					<TriangleExclamationPoint class="h-3 w-3" />
				{:else}
					<Info class="h-3 w-3" />
				{/if}
			</span>
			<div class="min-w-0 flex-1">
				<p class="truncate text-[12px] leading-tight font-semibold text-white" title={toast.title}>
					{toast.title}
				</p>
				{#if toast.detail}
					<p class="mt-0.5 truncate text-[11px] leading-tight text-white/55" title={toast.detail}>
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
