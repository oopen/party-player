<script lang="ts">
	import { LoaderCircle, TriangleExclamationPoint } from '@lucide/svelte';
	import { Dialog } from '@party-player/ui';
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

	let open = $state(true);

	function cancel() {
		if (busy) {
			// The shared dialog closes itself before calling onClose; stay open while busy.
			open = true;
			return;
		}
		open = false;
		oncancel();
	}

	function confirm() {
		if (busy) return;
		onconfirm();
	}
</script>

{#snippet footer()}
	<button type="button" class={buttonClass('secondary', 'md')} onclick={cancel} disabled={busy}>
		{cancelLabel}
	</button>
	<button type="button" class={buttonClass('danger', 'md')} onclick={confirm} disabled={busy}>
		{#if busy}
			<LoaderCircle class="h-4 w-4 animate-spin" aria-hidden="true" />
		{/if}
		{confirmLabel}
	</button>
{/snippet}

<Dialog
	bind:open
	size="sm"
	ariaLabel={title}
	showClose={false}
	layerClass="z-[78]"
	class="rounded-[28px] border-white/10 bg-[#14101f] shadow-[0_40px_90px_-30px_rgba(0,0,0,0.95)]"
	onClose={cancel}
	{footer}
>
	<div class="pt-0.5">
		<div
			class="flex h-11 w-11 items-center justify-center rounded-2xl border border-rose-400/25 bg-rose-500/15 text-rose-200"
			aria-hidden="true"
		>
			<TriangleExclamationPoint class="h-5 w-5" />
		</div>
		<h3 class="mt-4 text-lg font-bold tracking-tight text-white">{title}</h3>
		<p class="mt-1.5 text-sm leading-relaxed text-white/55">{message}</p>
	</div>
</Dialog>
