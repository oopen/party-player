<script lang="ts">
	import VirtualList from '../src/lib/components/VirtualList.svelte';

	let {
		items,
		itemHeight = 40,
		onEndReached
	}: {
		items: Array<{ id: string; label: string }>;
		itemHeight?: number;
		onEndReached?: () => void;
	} = $props();
</script>

<VirtualList {items} {itemHeight} key={(item) => (item as { id: string }).id} {onEndReached}>
	{#snippet children(item)}
		<span>{(item as { label: string }).label}</span>
	{/snippet}
</VirtualList>
