<script lang="ts">
	import { NowPlayingDeck, useI18n } from '@party-player/ui';
	import type { GuestController } from '../lib/guest-state.svelte';

	let { controller, onOpen }: { controller: GuestController; onOpen: () => void } = $props();
	const i18n = useI18n();
</script>

{#if controller.currentPlayback}
	<NowPlayingDeck
		variant="compact"
		playback={controller.currentPlayback}
		status={controller.playback}
		position={controller.currentPosition()}
		duration={controller.playback?.duration_secs ?? null}
		progress={controller.currentProgress()}
		liked={controller.currentLiked}
		likeCount={controller.currentLikeCount}
		canLike={controller.isMember}
		likeBusy={controller.likeBusy}
		onLike={() => controller.toggleLike()}
		skip={controller.currentSkip}
		myVote={controller.currentMyVote}
		participantId={controller.myParticipantId}
		canVote={controller.isMember}
		skipEligible={controller.skipEligibleForMe}
		skipBusy={controller.skipBusy}
		onSkip={() => controller.requestSkip()}
		{onOpen}
		openLabel={i18n.t('guest.player.openSheet')}
	/>
{/if}
