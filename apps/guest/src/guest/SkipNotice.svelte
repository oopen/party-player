<script lang="ts">
	import { Button, IconButton, useI18n } from '@party-player/ui';
	import { X } from '@lucide/svelte';
	import type { GuestController } from '../lib/guest-state.svelte';

	let { controller }: { controller: GuestController } = $props();
	const i18n = useI18n();
</script>

{#if controller.skipNotice}
	<div class="pp-safe-x mx-auto mb-2 w-full max-w-3xl" role="status" aria-live="polite">
		<div class="panel flex flex-wrap items-center gap-2 p-3">
			<p class="min-w-0 flex-1 text-sm font-semibold text-white">
				{i18n.t('skip.noticeText', { name: controller.skipNotice.requesterName })}
			</p>
			<Button
				variant="secondary"
				size="sm"
				disabled={!controller.isMember ||
					!controller.skipEligibleForMe ||
					controller.skipBusy ||
					Boolean(controller.currentMyVote)}
				onclick={() => controller.voteFromNotice('yes')}
			>
				{controller.currentMyVote === 'yes'
					? i18n.t('a11y.votedSkip')
					: i18n.t('guest.player.skipNoticeYes')}
			</Button>
			<Button
				variant="secondary"
				size="sm"
				disabled={!controller.isMember ||
					!controller.skipEligibleForMe ||
					controller.skipBusy ||
					Boolean(controller.currentMyVote)}
				onclick={() => controller.voteFromNotice('no')}
			>
				{controller.currentMyVote === 'no'
					? i18n.t('a11y.votedKeep')
					: i18n.t('guest.player.skipNoticeNo')}
			</Button>
			<IconButton
				label={i18n.t('skip.noticeDismiss')}
				size="sm"
				onclick={() => controller.dismissSkipNotice()}
			>
				<X class="h-4 w-4" aria-hidden="true" />
			</IconButton>
		</div>
	</div>
{/if}
