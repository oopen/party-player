<script lang="ts">
	import { HandHeart, X } from '@lucide/svelte';
	import type { SupportPromptState } from '../api';
	import { canDisplaySupportPrompt } from '../funding';
	import { t } from '../i18n';
	import { buttonClass } from '../ui';

	interface Props {
		state: SupportPromptState | null;
		eligible: boolean;
		suppressed?: boolean;
		busy?: boolean;
		openSupport: () => void;
		onSnooze: () => void;
		onOptOut: () => void;
		onDismiss: () => void;
	}

	let {
		state,
		eligible,
		suppressed = false,
		busy = false,
		openSupport,
		onSnooze,
		onOptOut,
		onDismiss
	}: Props = $props();

	const visible = $derived(Boolean(eligible) && !suppressed && canDisplaySupportPrompt(state));
</script>

{#if visible}
	<section
		aria-label={t('funding.prompt.regionLabel')}
		data-support-prompt
		class="shrink-0 border-b border-white/[0.07] bg-[#0d0a17]/95 px-3 py-2.5 sm:px-4"
	>
		<div class="mx-auto flex w-full max-w-[1180px] flex-wrap items-center gap-2.5 sm:gap-3">
			<span
				class="flex h-8 w-8 shrink-0 items-center justify-center rounded-xl border border-fuchsia-300/20 bg-fuchsia-500/10 text-fuchsia-100"
				aria-hidden="true"
			>
				<HandHeart class="h-4 w-4" />
			</span>
			<div class="min-w-[12rem] flex-1 leading-snug">
				<p class="text-xs font-semibold text-white sm:text-sm">{t('funding.prompt.title')}</p>
				<p class="mt-0.5 text-[11px] leading-relaxed text-white/55">
					{t('funding.prompt.body')}
				</p>
			</div>
			<div class="flex flex-wrap items-center gap-1.5">
				<button
					type="button"
					class={buttonClass('ghost', 'xs')}
					onclick={onSnooze}
					disabled={busy}
					title={t('funding.prompt.notNowTitle')}
				>
					{t('funding.prompt.notNow')}
				</button>
				<button
					type="button"
					class={buttonClass('ghost', 'xs')}
					onclick={onOptOut}
					disabled={busy}
					title={t('funding.prompt.optOutTitle')}
				>
					{t('funding.prompt.optOut')}
				</button>
				<button
					type="button"
					class={buttonClass('primary', 'xs')}
					onclick={openSupport}
					disabled={busy}
				>
					{t('funding.prompt.support')}
				</button>
				<button
					type="button"
					class="flex h-7 w-7 shrink-0 items-center justify-center rounded-full text-white/45 transition hover:bg-white/[0.08] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-40"
					onclick={onDismiss}
					disabled={busy}
					aria-label={t('funding.prompt.dismiss')}
					title={t('funding.prompt.dismiss')}
				>
					<X class="h-3.5 w-3.5" />
				</button>
			</div>
		</div>
	</section>
{/if}
