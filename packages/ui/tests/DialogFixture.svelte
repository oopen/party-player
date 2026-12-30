<script lang="ts">
	import Button from '../src/lib/components/Button.svelte';
	import ConfirmDialog from '../src/lib/components/ConfirmDialog.svelte';
	import Dialog from '../src/lib/components/Dialog.svelte';

	let {
		onDialogClose,
		onConfirm,
		onCancel
	}: {
		onDialogClose?: () => void;
		onConfirm?: () => void;
		onCancel?: () => void;
	} = $props();

	let dialogOpen = $state(false);
	let confirmOpen = $state(false);
</script>

<main>
	<Button onclick={() => (dialogOpen = true)}>Open dialog</Button>
	<Button onclick={() => (confirmOpen = true)}>Open confirm</Button>
	<Dialog bind:open={dialogOpen} title="Test dialog" onClose={onDialogClose}>
		<p>Dialog body</p>
		<Button>First action</Button>
		<Button>Second action</Button>
	</Dialog>
	<ConfirmDialog
		bind:open={confirmOpen}
		title="Leave this party?"
		message="Your session will end."
		tone="danger"
		confirmLabel="Leave party"
		cancelLabel="Stay"
		onConfirm={onConfirm ?? (() => {})}
		{onCancel}
	/>
</main>
