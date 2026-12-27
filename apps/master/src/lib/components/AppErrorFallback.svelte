<script lang="ts">
	import { ArrowLeft, RefreshCw, RotateCw, TriangleExclamationPoint } from '@lucide/svelte';

	interface Props {
		title?: string;
		message?: string;
		retryLabel?: string;
		onRetry?: (() => void) | null;
		onBack?: (() => void) | null;
	}

	let {
		title = 'This screen hit a snag',
		message = 'Something unexpected happened while rendering the interface. Your party and music keep running in the background.',
		retryLabel = 'Try again',
		onRetry = null,
		onBack = null
	}: Props = $props();

	function reload() {
		if (typeof window !== 'undefined') window.location.reload();
	}
</script>

<section
	class="flex min-h-[100dvh] w-full items-center justify-center bg-[#07060c] px-4 py-10 text-white"
	role="alert"
	aria-live="assertive"
>
	<div
		class="w-full max-w-md rounded-3xl border border-white/10 bg-[#120f1c]/95 p-6 shadow-[0_28px_80px_-28px_rgba(0,0,0,0.95)]"
	>
		<div class="flex items-start gap-4">
			<span
				class="flex h-11 w-11 shrink-0 items-center justify-center rounded-2xl border border-rose-400/25 bg-rose-500/15 text-rose-200"
			>
				<TriangleExclamationPoint class="h-5 w-5" />
			</span>
			<div class="min-w-0 flex-1">
				<p class="text-[11px] font-semibold tracking-[0.18em] text-white/40 uppercase">
					Party Player
				</p>
				<h1 class="mt-1 text-lg font-semibold text-white">{title}</h1>
				<p class="mt-2 text-sm leading-relaxed text-white/60">{message}</p>
			</div>
		</div>

		<div class="mt-5 flex flex-wrap gap-2">
			{#if onRetry}
				<button
					type="button"
					class="bg-accent-gradient inline-flex h-10 items-center justify-center gap-2 rounded-full px-4 text-sm font-semibold text-white shadow-[0_12px_32px_-12px_rgba(217,70,239,0.7)] transition hover:brightness-110 focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:ring-offset-2 focus-visible:ring-offset-[#07060c] focus-visible:outline-none active:scale-[0.97]"
					onclick={() => onRetry?.()}
				>
					<RotateCw class="h-4 w-4" />
					{retryLabel}
				</button>
			{/if}
			<button
				type="button"
				class="inline-flex h-10 items-center justify-center gap-2 rounded-full border border-white/10 bg-white/[0.06] px-4 text-sm font-semibold text-white/90 transition hover:border-white/20 hover:bg-white/[0.11] focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:ring-offset-2 focus-visible:ring-offset-[#07060c] focus-visible:outline-none active:scale-[0.97]"
				onclick={reload}
			>
				<RefreshCw class="h-4 w-4" />
				Reload interface
			</button>
			{#if onBack}
				<button
					type="button"
					class="inline-flex h-10 items-center justify-center gap-2 rounded-full px-4 text-sm font-semibold text-white/65 transition hover:bg-white/[0.07] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none active:scale-[0.97]"
					onclick={() => onBack?.()}
				>
					<ArrowLeft class="h-4 w-4" />
					Back
				</button>
			{/if}
		</div>
	</div>
</section>
