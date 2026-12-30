<script lang="ts">
	import {
		BookOpen,
		Bug,
		ExternalLink,
		HandHeart,
		MessageCircle,
		Share2,
		Star,
		type LucideIcon
	} from '@lucide/svelte';
	import { PROJECT_LINKS, loadFundingData, safeExternalUrl, type FundingData } from '../funding';
	import { t, type MessageKey } from '../i18n';
	import { EYEBROW, ICON_TILE, buttonClass } from '../ui';

	interface Props {
		data?: FundingData;
		onBack?: () => void;
		onOpenContributors?: () => void;
	}

	interface HelpLink {
		key: string;
		icon: LucideIcon;
		titleKey: MessageKey;
		detailKey: MessageKey;
		actionKey: MessageKey;
		href: string | null;
		share: boolean;
	}

	let { data, onBack, onOpenContributors }: Props = $props();

	const defaultFunding = loadFundingData();
	const funding = $derived(data ?? defaultFunding);
	const channels = $derived.by(() =>
		funding.channels.flatMap((channel) => {
			const href = safeExternalUrl(channel.url);
			return href ? [{ ...channel, href }] : [];
		})
	);
	const helpLinks: HelpLink[] = [
		{
			key: 'share',
			icon: Share2,
			titleKey: 'funding.support.action.share.title',
			detailKey: 'funding.support.action.share.detail',
			actionKey: 'funding.support.action.share.action',
			href: null,
			share: true
		},
		{
			key: 'star',
			icon: Star,
			titleKey: 'funding.support.action.star.title',
			detailKey: 'funding.support.action.star.detail',
			actionKey: 'funding.support.action.star.action',
			href: safeExternalUrl(PROJECT_LINKS.repository),
			share: false
		},
		{
			key: 'issues',
			icon: Bug,
			titleKey: 'funding.support.action.issues.title',
			detailKey: 'funding.support.action.issues.detail',
			actionKey: 'funding.support.action.issues.action',
			href: safeExternalUrl(PROJECT_LINKS.issues),
			share: false
		},
		{
			key: 'discussions',
			icon: MessageCircle,
			titleKey: 'funding.support.action.discussions.title',
			detailKey: 'funding.support.action.discussions.detail',
			actionKey: 'funding.support.action.discussions.action',
			href: safeExternalUrl(PROJECT_LINKS.discussions),
			share: false
		},
		{
			key: 'docs',
			icon: BookOpen,
			titleKey: 'funding.support.action.docs.title',
			detailKey: 'funding.support.action.docs.detail',
			actionKey: 'funding.support.action.docs.action',
			href: safeExternalUrl(PROJECT_LINKS.contributing),
			share: false
		},
		{
			key: 'feedback',
			icon: MessageCircle,
			titleKey: 'funding.support.action.feedback.title',
			detailKey: 'funding.support.action.feedback.detail',
			actionKey: 'funding.support.action.feedback.action',
			href: safeExternalUrl(PROJECT_LINKS.issues),
			share: false
		}
	];

	let shareStatus = $state<string | null>(null);

	async function shareProject() {
		const url = safeExternalUrl(PROJECT_LINKS.repository);
		if (!url) return;
		try {
			if (typeof navigator !== 'undefined' && typeof navigator.share === 'function') {
				await navigator.share({ title: 'Party Player', url });
				shareStatus = t('funding.support.shareDone');
			} else if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
				await navigator.clipboard.writeText(url);
				shareStatus = t('funding.support.shareCopied');
			} else {
				shareStatus = t('funding.support.shareUnavailable');
			}
		} catch {
			shareStatus = t('funding.support.shareFailed');
		}
	}
</script>

<div class="mx-auto w-full max-w-[900px] space-y-3 p-3 sm:space-y-5 sm:p-5 lg:p-7">
	<header class="flex flex-wrap items-start justify-between gap-3">
		<div class="min-w-0">
			<p class={EYEBROW}>{t('funding.support.eyebrow')}</p>
			<h2 class="mt-0.5 text-xl font-extrabold tracking-tight text-white sm:mt-1 sm:text-2xl">
				{t('funding.support.title')}
			</h2>
			<p class="mt-1 max-w-2xl text-xs leading-relaxed text-white/50 sm:text-sm">
				{t('funding.support.subtitle')}
			</p>
		</div>
		{#if onBack}
			<button type="button" class={buttonClass('secondary', 'sm')} onclick={onBack}>
				{t('funding.support.back')}
			</button>
		{/if}
	</header>

	<section
		aria-labelledby="support-channels-title"
		class="panel rounded-3xl p-3.5 sm:rounded-[28px] sm:p-5 lg:p-6"
	>
		<div class="flex items-start gap-2.5 sm:gap-3">
			<span class="{ICON_TILE} text-fuchsia-200">
				<HandHeart class="h-5 w-5" />
			</span>
			<div class="min-w-0">
				<h3
					id="support-channels-title"
					class="text-[15px] font-extrabold tracking-tight text-white sm:text-base"
				>
					{t('funding.support.channelsHeading')}
				</h3>
				<p class="mt-0.5 text-[11px] leading-relaxed text-white/45 sm:text-xs">
					{t('funding.support.channelsNote')}
				</p>
			</div>
		</div>

		{#if channels.length === 0}
			<div
				class="mt-3 rounded-2xl border border-dashed border-white/10 bg-white/[0.02] p-3 sm:mt-4 sm:p-4"
			>
				<p class="text-sm font-semibold text-white/85">
					{t('funding.support.channelsPendingTitle')}
				</p>
				<p class="mt-1 text-xs leading-relaxed text-white/50">
					{t('funding.support.channelsPendingBody')}
				</p>
				<p class="mt-2 text-[11px] leading-relaxed text-white/40">
					{t('funding.support.channelsPendingNote')}
				</p>
			</div>
		{:else}
			<ul
				class="mt-3 grid gap-2 sm:mt-4 sm:grid-cols-2"
				aria-label={t('funding.support.channelsHeading')}
			>
				{#each channels as channel (channel.id)}
					<li>
						<a
							href={channel.href}
							target="_blank"
							rel="noopener noreferrer"
							class="flex h-full items-start justify-between gap-3 rounded-2xl border border-white/[0.07] bg-white/[0.03] p-3 transition hover:border-fuchsia-300/30 hover:bg-fuchsia-500/10 focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none sm:p-4"
							aria-label={t('funding.support.channelsOpen', {
								provider: t(channel.labelKey)
							})}
							title={t('funding.support.externalAria', { label: t(channel.labelKey) })}
						>
							<span class="min-w-0">
								<span class="block text-sm font-semibold text-white/90">
									{t(channel.labelKey)}
								</span>
								<span class="mt-0.5 block text-[11px] leading-relaxed text-white/45">
									{t(channel.descriptionKey)}
								</span>
							</span>
							<ExternalLink class="mt-0.5 h-4 w-4 shrink-0 text-white/35" aria-hidden="true" />
						</a>
					</li>
				{/each}
			</ul>
		{/if}
	</section>

	{#if onOpenContributors}
		<section
			aria-labelledby="support-contributors-title"
			class="panel rounded-3xl p-3.5 sm:rounded-[28px] sm:p-5 lg:p-6"
		>
			<div class="flex flex-wrap items-start justify-between gap-3">
				<div class="min-w-0">
					<h3
						id="support-contributors-title"
						class="text-[15px] font-extrabold tracking-tight text-white sm:text-base"
					>
						{t('funding.support.contributorsLink')}
					</h3>
					<p class="mt-0.5 text-[11px] leading-relaxed text-white/45 sm:text-xs">
						{t('funding.support.contributorsHint')}
					</p>
				</div>
				<button type="button" class={buttonClass('secondary', 'sm')} onclick={onOpenContributors}>
					{t('funding.support.contributorsLink')}
				</button>
			</div>
		</section>
	{/if}

	<section
		aria-labelledby="support-other-title"
		class="panel rounded-3xl p-3.5 sm:rounded-[28px] sm:p-5 lg:p-6"
	>
		<div class="min-w-0">
			<h3
				id="support-other-title"
				class="text-[15px] font-extrabold tracking-tight text-white sm:text-base"
			>
				{t('funding.support.otherWaysHeading')}
			</h3>
			<p class="mt-0.5 text-[11px] leading-relaxed text-white/45 sm:text-xs">
				{t('funding.support.otherWaysSubtitle')}
			</p>
		</div>
		<ul
			class="mt-3 grid gap-2 sm:mt-4 sm:grid-cols-2"
			aria-label={t('funding.support.otherWaysHeading')}
		>
			{#each helpLinks as item (item.key)}
				{const Icon = $derived(item.icon)}
				<li
					class="flex h-full flex-col justify-between gap-3 rounded-2xl border border-white/[0.06] bg-white/[0.02] p-3 sm:p-4"
				>
					<div class="flex items-start gap-2.5">
						<span
							class="flex h-8 w-8 shrink-0 items-center justify-center rounded-xl border border-white/[0.07] bg-white/[0.04] text-fuchsia-100"
						>
							<Icon class="h-4 w-4" aria-hidden="true" />
						</span>
						<div class="min-w-0">
							<p class="text-sm font-semibold text-white/90">{t(item.titleKey)}</p>
							<p class="mt-0.5 text-[11px] leading-relaxed text-white/45">
								{t(item.detailKey)}
							</p>
						</div>
					</div>
					{#if item.share}
						<button
							type="button"
							class={buttonClass('secondary', 'sm', 'w-full')}
							onclick={() => void shareProject()}
							title={t('funding.support.action.share.action')}
						>
							<Share2 class="h-3.5 w-3.5" aria-hidden="true" />
							{t(item.actionKey)}
						</button>
					{:else if item.href}
						<a
							href={item.href}
							target="_blank"
							rel="noopener noreferrer"
							class="inline-flex h-9 w-full shrink-0 items-center justify-center gap-1.5 rounded-full border border-white/10 bg-white/[0.06] px-3.5 text-[13px] font-semibold whitespace-nowrap text-white/90 transition duration-150 ease-out hover:border-white/20 hover:bg-white/[0.11] focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:ring-offset-2 focus-visible:ring-offset-[#07060c] focus-visible:outline-none"
							title={t('funding.support.externalAria', { label: t(item.actionKey) })}
						>
							<ExternalLink class="h-3.5 w-3.5" aria-hidden="true" />
							{t(item.actionKey)}
						</a>
					{/if}
				</li>
			{/each}
		</ul>
		{#if shareStatus}
			<p
				role="status"
				aria-live="polite"
				class="mt-2.5 rounded-2xl border border-white/[0.06] bg-white/[0.02] px-3 py-2 text-[11px] leading-relaxed text-white/55"
			>
				{shareStatus}
			</p>
		{/if}
	</section>
</div>
