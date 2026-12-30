<script lang="ts">
	import { Button } from '@party-player/ui';
	import { useI18n } from '@party-player/ui';

	type Props = {
		open: boolean;
		onRefresh: () => void;
		onLater: () => void;
	};

	let { open, onRefresh, onLater }: Props = $props();
	const i18n = useI18n();
</script>

{#if open}
	<div
		class="fixed inset-x-0 bottom-0 z-[70] flex justify-center px-3 pb-[max(0.75rem,var(--pp-safe-bottom))]"
		role="status"
		aria-live="polite"
	>
		<div class="panel flex w-full max-w-md flex-wrap items-center gap-3 p-3">
			<div class="min-w-0 flex-1">
				<p class="text-sm font-semibold text-white">{i18n.t('guest.player.updatePromptTitle')}</p>
				<p class="text-xs text-white/60">{i18n.t('guest.player.updatePromptDetail')}</p>
			</div>
			<Button variant="ghost" size="sm" onclick={onLater}>
				{i18n.t('guest.player.updatePromptLater')}
			</Button>
			<Button variant="primary" size="sm" onclick={onRefresh}>
				{i18n.t('guest.player.updatePromptRefresh')}
			</Button>
		</div>
	</div>
{/if}
