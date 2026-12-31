<script lang="ts">
	import { useI18n } from '../i18n/svelte.svelte';
	import Button from './Button.svelte';
	import Dialog from './Dialog.svelte';

	type Props = {
		open?: boolean;
		title: string;
		message: string;
		confirmLabel?: string;
		cancelLabel?: string;
		tone?: 'default' | 'danger';
		busy?: boolean;
		onConfirm: () => void;
		onCancel?: () => void;
	};

	let {
		open = $bindable(false),
		title,
		message,
		confirmLabel,
		cancelLabel,
		tone = 'default',
		busy = false,
		onConfirm,
		onCancel
	}: Props = $props();

	const i18n = useI18n();
	const resolvedConfirm = $derived(confirmLabel ?? i18n.t('ui.confirm'));
	const resolvedCancel = $derived(cancelLabel ?? i18n.t('ui.cancel'));

	function cancel() {
		if (busy) {
			// Dialog already toggled open before calling onClose; keep it open while busy.
			open = true;
			return;
		}
		open = false;
		onCancel?.();
	}
</script>

{#snippet footer()}
	<Button variant="secondary" disabled={busy} onclick={cancel}>
		{resolvedCancel}
	</Button>
	<Button
		variant={tone === 'danger' ? 'danger' : 'primary'}
		loading={busy}
		disabled={busy}
		onclick={() => {
			if (!busy) onConfirm();
		}}
	>
		{resolvedConfirm}
	</Button>
{/snippet}

<Dialog bind:open {title} size="sm" showClose={false} layerClass="z-[78]" onClose={cancel} {footer}>
	<p class="text-sm text-white/70">{message}</p>
</Dialog>
