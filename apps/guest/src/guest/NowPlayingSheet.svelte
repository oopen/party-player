<script lang="ts">
	import { NowPlayingDeck, Sheet, useI18n } from '@party-player/ui';
	import type { SkipVoteChoice } from '@party-player/shared';
	import type { GuestController } from '../lib/guest-state.svelte';

	type Props = {
		controller: GuestController;
		open?: boolean;
		onClose?: () => void;
	};

	let { controller, open = $bindable(false), onClose }: Props = $props();
	const i18n = useI18n();

	function handleClose() {
		open = false;
		onClose?.();
	}
</script>

<Sheet
	bind:open
	title={i18n.t('guest.player.sheetTitle')}
	closeLabel={i18n.t('guest.player.closeSheet')}
	onClose={handleClose}
>
	<NowPlayingDeck
		variant="expanded"
		playback={controller.currentPlayback}
		status={controller.playback}
		position={controller.currentPosition()}
		duration={controller.playback?.duration_secs ?? null}
		progress={controller.currentProgress()}
		peaks={controller.currentWaveformPeaks}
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
		showSkipPanel
		onSkip={() => controller.requestSkip()}
		onVote={(choice: SkipVoteChoice) => controller.castVote(choice)}
		hostBadge={controller.currentHostBadge}
		onArtistClick={(artist: string) => {
			handleClose();
			controller.openArtist(artist);
		}}
	/>
</Sheet>
