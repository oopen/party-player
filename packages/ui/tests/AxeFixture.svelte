<script lang="ts">
	import Badge from '../src/lib/components/Badge.svelte';
	import Button from '../src/lib/components/Button.svelte';
	import Input from '../src/lib/components/Input.svelte';
	import Tabs from '../src/lib/components/Tabs.svelte';
</script>

<main>
	<h1>Party Player test surface</h1>
	<Badge tone="emerald">Cached</Badge>
	<Button variant="primary">Search music</Button>
	<Input label="Display name" value="" placeholder="Your name" />
	<Tabs
		label="Sections"
		value="search"
		tabs={[
			{ id: 'search', label: 'Search' },
			{ id: 'queue', label: 'Queue' }
		]}
	/>
</main>
