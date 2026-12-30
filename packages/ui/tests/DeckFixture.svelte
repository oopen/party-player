<script lang="ts">
	import NowPlayingDeck from '../src/lib/components/NowPlayingDeck.svelte';

	let { onExtra }: { onExtra?: () => void } = $props();
</script>

<NowPlayingDeck
	variant="expanded"
	playback={{
		playback_id: 'pb-1',
		round: 2,
		participant: 'p2',
		display_name: 'Alice',
		title: 'One More Time',
		provider: 'youtube',
		source_id: 'abc123',
		artist: 'Daft Punk',
		cached: true,
		like_count: 2,
		liked_by: ['p1']
	}}
	status={{ playing: true, paused: false, preparing: false, duration_secs: 320, position_secs: 32 }}
	progress={0.1}
	peaks={[0.2, 0.8, 0.4, 0.9]}
	liked={false}
	canLike
	onLike={() => {}}
>
	{#snippet actions()}
		<button type="button" onclick={() => onExtra?.()}>Host action</button>
	{/snippet}
</NowPlayingDeck>
