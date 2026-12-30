<script lang="ts">
	import type { Snippet } from 'svelte';
	import Dialog from './Dialog.svelte';

	type Props = {
		open?: boolean;
		title?: string;
		description?: string;
		ariaLabel?: string;
		showClose?: boolean;
		closeLabel?: string;
		initialFocusSelector?: string;
		class?: string;
		children?: Snippet;
		footer?: Snippet;
		onClose?: () => void;
	};

	let {
		open = $bindable(false),
		title,
		description,
		ariaLabel,
		showClose = true,
		closeLabel,
		initialFocusSelector,
		class: className = '',
		children,
		footer,
		onClose
	}: Props = $props();
</script>

<Dialog
	bind:open
	variant="sheet"
	{title}
	{description}
	{ariaLabel}
	{showClose}
	{closeLabel}
	{initialFocusSelector}
	class={className}
	{onClose}
	{children}
	{footer}
/>
