<script lang="ts">
	import { scale } from 'svelte/transition';
	import { cubicOut } from 'svelte/easing';
	import { LoaderCircle, TriangleExclamationPoint } from '@lucide/svelte';
	import { buttonClass } from '../ui';

	interface Props {
		title: string;
		message: string;
		confirmLabel?: string;
		cancelLabel?: string;
		busy?: boolean;
		onconfirm: () => void;
		oncancel: () => void;
	}

	let {
		title,
		message,
		confirmLabel = 'Remove',
		cancelLabel = 'Cancel',
		busy = false,
		onconfirm,
		oncancel
	}: Props = $props();

	let cancelBtnEl = $state<HTMLButtonElement | null>(null);

	$effect(() => {
		cancelBtnEl?.focus();
	});
</script>

<div class="fixed inset-0 z-[70] flex items-center justify-center p-4">
	<button
		type="button"
		class="absolute inset-0 cursor-default bg-black/70 backdrop-blur-sm"
		onclick={oncancel}
		aria-label="Cancel"
	></button>
	<div
		role="alertdialog"
		aria-modal="true"
		aria-labelledby="confirm-dialog-title"
		aria-describedby="confirm-dialog-message"
		class="relative w-full max-w-sm rounded-[28px] border border-white/10 bg-[#14101f] p-6 shadow-[0_40px_90px_-30px_rgba(0,0,0,0.95)]"
		transition:scale={{ start: 0.94, duration: 180, easing: cubicOut }}
	>
		<div
			class="flex h-11 w-11 items-center justify-center rounded-2xl border border-rose-400/25 bg-rose-500/15 text-rose-200"
		>
			<TriangleExclamationPoint class="h-5 w-5" />
		</div>
		<h3 id="confirm-dialog-title" class="mt-4 text-lg font-bold tracking-tight text-white">
			{title}
		</h3>
		<p id="confirm-dialog-message" class="mt-1.5 text-sm leading-relaxed text-white/55">
			{message}
		</p>
		<div class="mt-6 flex items-center justify-end gap-2">
			<button
				bind:this={cancelBtnEl}
				type="button"
				class={buttonClass('secondary', 'md')}
				onclick={oncancel}
				disabled={busy}
			>
				{cancelLabel}
			</button>
			<button type="button" class={buttonClass('danger', 'md')} onclick={onconfirm} disabled={busy}>
				{#if busy}
					<LoaderCircle class="h-4 w-4 animate-spin" />
				{/if}
				{confirmLabel}
			</button>
		</div>
	</div>
</div>
