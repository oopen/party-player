<script lang="ts">
	import { Button, QueueList, SkipVotePanel, Surface, useI18n } from '@party-player/ui';
	import type { SkipVoteChoice } from '@party-player/shared';
	import type { GuestController } from '../lib/guest-state.svelte';

	let {
		controller,
		onSearch
	}: {
		controller: GuestController;
		onSearch?: () => void;
	} = $props();
	const i18n = useI18n();

	const turn = $derived(controller.currentTurnInfo);
	const proposals = $derived(controller.snapshot?.pending_proposals ?? []);
	const currentRound = $derived(controller.snapshot?.current_round?.number ?? null);
	const turnTitle = $derived(i18n.t(turn.titleKey, turn.params));
	const turnSubtitle = $derived(i18n.t(turn.subtitleKey, turn.params));
	const showSkipPanel = $derived(Boolean(controller.currentPlayback && controller.currentSkip));
</script>

<div class="flex flex-col gap-3">
	<Surface tone="panel" class="p-4">
		<div class="flex items-start justify-between gap-3">
			<div class="min-w-0">
				<p class="text-[11px] font-semibold tracking-[0.16em] text-white/40 uppercase">
					{i18n.t('guest.queue.turnTitle')}
				</p>
				<h2 class="mt-1 text-lg font-bold text-white">{turnTitle}</h2>
				<p class="mt-1 text-sm text-white/55">{turnSubtitle}</p>
			</div>
			{#if turn.round != null}
				<span
					class="shrink-0 rounded-full border border-white/10 bg-white/[0.05] px-2.5 py-1 text-[11px] font-semibold text-white/65"
				>
					{i18n.t('guest.queue.roundLabel', { round: turn.round })}
				</span>
			{/if}
		</div>
		{#if onSearch && (turn.state === 'empty' || turn.state === 'rolling' || turn.state === 'setup')}
			<div class="mt-3">
				<Button variant="primary" size="sm" onclick={onSearch}>
					{i18n.t('guest.tabs.search')}
				</Button>
			</div>
		{/if}
	</Surface>

	{#if showSkipPanel}
		<SkipVotePanel
			playback={controller.currentPlayback}
			skip={controller.currentSkip}
			myVote={controller.currentMyVote}
			participantId={controller.myParticipantId}
			isMember={controller.isMember}
			eligible={controller.skipEligibleForMe}
			busy={controller.skipBusy}
			onSkip={() => controller.requestSkip()}
			onVote={(choice: SkipVoteChoice) => controller.castVote(choice)}
		/>
	{/if}

	<Surface tone="panel" class="p-4">
		<div class="mb-2 flex items-center justify-between gap-2">
			<h2 class="text-sm font-semibold text-white">{i18n.t('guest.queue.title')}</h2>
			{#if controller.queueCount > 0}
				<span class="rounded-full bg-white/[0.06] px-2 py-0.5 text-[11px] text-white/60">
					{controller.queueCount === 1
						? i18n.t('queue.trackCountOne')
						: i18n.t('queue.trackCount', { count: controller.queueCount })}
				</span>
			{/if}
		</div>
		<QueueList
			{proposals}
			{currentRound}
			myParticipantId={controller.myParticipantId}
			hostLabel={controller.hostLabel}
			onArtistClick={(artist: string) => controller.openArtist(artist)}
		/>
	</Surface>
</div>
