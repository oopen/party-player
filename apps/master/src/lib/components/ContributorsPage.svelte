<script lang="ts">
	import { Award, ExternalLink, HandHeart, ShieldCheck, Users } from '@lucide/svelte';
	import {
		SUPPORTER_PLATFORM_BY_ID,
		loadFundingData,
		safeExternalUrl,
		type FundingData
	} from '../funding';
	import { t } from '../i18n';
	import { EYEBROW, ICON_TILE, buttonClass } from '../ui';

	interface Props {
		data?: FundingData;
		onBack?: () => void;
		onOpenSupport?: () => void;
	}

	let { data, onBack, onOpenSupport }: Props = $props();

	const defaultFunding = loadFundingData();
	const funding = $derived(data ?? defaultFunding);
	const contributors = $derived.by(() =>
		funding.contributors.flatMap((contributor) => {
			const href = contributor.url ? safeExternalUrl(contributor.url) : null;
			return [
				{
					...contributor,
					href,
					key: `${contributor.name}\u0000${contributor.role ?? ''}\u0000${href ?? ''}`
				}
			];
		})
	);
	const supporters = $derived.by(() =>
		funding.supporters.flatMap((supporter) => {
			const href = supporter.url ? safeExternalUrl(supporter.url) : null;
			const platform = SUPPORTER_PLATFORM_BY_ID[supporter.platform];
			return [
				{
					...supporter,
					href,
					platformLabelKey: platform.labelKey,
					key: `${supporter.platform}\u0000${supporter.name}\u0000${href ?? ''}`
				}
			];
		})
	);
	const snapshotDate = $derived.by(() => {
		const raw = funding.supportersUpdatedAt;
		if (!raw) return null;
		const parsed = new Date(raw);
		if (Number.isNaN(parsed.getTime())) return null;
		try {
			return new Intl.DateTimeFormat(undefined, { dateStyle: 'medium' }).format(parsed);
		} catch {
			return raw;
		}
	});
	const supporterSnapshotMissing = $derived(funding.supportersUpdatedAt === null);
</script>

<div class="mx-auto w-full max-w-[900px] space-y-3 p-3 sm:space-y-5 sm:p-5 lg:p-7">
	<header class="flex flex-wrap items-start justify-between gap-3">
		<div class="min-w-0">
			<p class={EYEBROW}>{t('funding.contributors.eyebrow')}</p>
			<h2 class="mt-0.5 text-xl font-extrabold tracking-tight text-white sm:mt-1 sm:text-2xl">
				{t('funding.contributors.title')}
			</h2>
			<p class="mt-1 max-w-2xl text-xs leading-relaxed text-white/50 sm:text-sm">
				{t('funding.contributors.subtitle')}
			</p>
		</div>
		<div class="flex flex-wrap items-center gap-2">
			{#if onOpenSupport}
				<button type="button" class={buttonClass('primary', 'sm')} onclick={onOpenSupport}>
					<HandHeart class="h-3.5 w-3.5" aria-hidden="true" />
					{t('funding.contributors.backSupport')}
				</button>
			{/if}
			{#if onBack}
				<button type="button" class={buttonClass('secondary', 'sm')} onclick={onBack}>
					{t('funding.contributors.back')}
				</button>
			{/if}
		</div>
	</header>

	<section
		aria-labelledby="contributors-list-title"
		class="panel rounded-3xl p-3.5 sm:rounded-[28px] sm:p-5 lg:p-6"
	>
		<div class="flex items-start gap-2.5 sm:gap-3">
			<span class="{ICON_TILE} text-fuchsia-200">
				<Users class="h-5 w-5" />
			</span>
			<div class="min-w-0">
				<h3
					id="contributors-list-title"
					class="text-[15px] font-extrabold tracking-tight text-white sm:text-base"
				>
					{t('funding.contributors.contributorsHeading')}
				</h3>
				<p class="mt-0.5 text-[11px] leading-relaxed text-white/45 sm:text-xs">
					{t('funding.contributors.contributorsEmptyHint')}
				</p>
			</div>
		</div>

		{#if contributors.length === 0}
			<div
				class="mt-3 rounded-2xl border border-dashed border-white/10 bg-white/[0.02] p-3 text-center sm:mt-4 sm:p-4"
			>
				<p class="text-sm font-semibold text-white/80">
					{t('funding.contributors.contributorsEmpty')}
				</p>
			</div>
		{:else}
			<ul
				class="mt-3 grid gap-2 sm:mt-4 sm:grid-cols-2"
				aria-label={t('funding.contributors.contributorsHeading')}
			>
				{#each contributors as contributor (contributor.key)}
					<li
						class="flex items-start justify-between gap-3 rounded-2xl border border-white/[0.06] bg-white/[0.02] p-3 sm:p-4"
					>
						<div class="min-w-0">
							<p class="truncate text-sm font-semibold text-white/90">{contributor.name}</p>
							{#if contributor.role}
								<p class="mt-0.5 text-[11px] text-white/45">{contributor.role}</p>
							{/if}
						</div>
						{#if contributor.href}
							<a
								href={contributor.href}
								target="_blank"
								rel="noopener noreferrer"
								class="flex h-8 w-8 shrink-0 items-center justify-center rounded-full border border-white/10 bg-white/[0.04] text-white/70 transition hover:bg-white/[0.09] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
								aria-label={t('funding.contributors.profileLabel', {
									name: contributor.name
								})}
								title={t('funding.contributors.profileLink')}
							>
								<ExternalLink class="h-3.5 w-3.5" aria-hidden="true" />
							</a>
						{/if}
					</li>
				{/each}
			</ul>
		{/if}
	</section>

	<section
		aria-labelledby="supporters-list-title"
		class="panel rounded-3xl p-3.5 sm:rounded-[28px] sm:p-5 lg:p-6"
	>
		<div class="flex items-start gap-2.5 sm:gap-3">
			<span class="{ICON_TILE} text-amber-200">
				<Award class="h-5 w-5" />
			</span>
			<div class="min-w-0">
				<h3
					id="supporters-list-title"
					class="text-[15px] font-extrabold tracking-tight text-white sm:text-base"
				>
					{t('funding.contributors.supportersHeading')}
				</h3>
				<p class="mt-0.5 text-[11px] leading-relaxed text-white/45 sm:text-xs">
					{t('funding.contributors.supportersEmptyHint')}
				</p>
			</div>
		</div>

		{#if supporters.length === 0}
			<div
				class="mt-3 rounded-2xl border border-dashed border-white/10 bg-white/[0.02] p-3 text-center sm:mt-4 sm:p-4"
			>
				<p class="text-sm font-semibold text-white/80">
					{t('funding.contributors.supportersEmpty')}
				</p>
				<p class="mt-1 text-[11px] leading-relaxed text-white/45">
					{t('funding.contributors.supportersEmptyHint')}
				</p>
			</div>
		{:else}
			<ul
				class="mt-3 grid gap-2 sm:mt-4 sm:grid-cols-2"
				aria-label={t('funding.contributors.supportersHeading')}
			>
				{#each supporters as supporter (supporter.key)}
					<li
						class="flex items-start justify-between gap-3 rounded-2xl border border-white/[0.06] bg-white/[0.02] p-3 sm:p-4"
					>
						<div class="min-w-0">
							<p class="truncate text-sm font-semibold text-white/90">{supporter.name}</p>
							<span
								class="mt-1 inline-flex items-center rounded-full border border-white/[0.08] bg-white/[0.04] px-2 py-0.5 text-[10px] font-semibold text-white/55"
							>
								{t(supporter.platformLabelKey)}
							</span>
						</div>
						{#if supporter.href}
							<a
								href={supporter.href}
								target="_blank"
								rel="noopener noreferrer"
								class="flex h-8 w-8 shrink-0 items-center justify-center rounded-full border border-white/10 bg-white/[0.04] text-white/70 transition hover:bg-white/[0.09] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
								aria-label={t('funding.contributors.profileLabel', {
									name: supporter.name
								})}
								title={t('funding.contributors.profileLink')}
							>
								<ExternalLink class="h-3.5 w-3.5" aria-hidden="true" />
							</a>
						{/if}
					</li>
				{/each}
			</ul>
		{/if}

		{#if snapshotDate}
			<p class="mt-3 text-[11px] text-white/40">
				{t('funding.contributors.supportersUpdated', { date: snapshotDate })}
			</p>
		{:else if supporterSnapshotMissing}
			<p class="mt-3 text-[11px] leading-relaxed text-white/40">
				{t('funding.contributors.snapshotFallback')}
			</p>
		{/if}
	</section>

	<p
		class="flex items-start gap-2 rounded-2xl border border-white/[0.06] bg-white/[0.02] px-3 py-2.5 text-[11px] leading-relaxed text-white/45"
	>
		<ShieldCheck class="mt-0.5 h-3.5 w-3.5 shrink-0 text-emerald-200/70" aria-hidden="true" />
		<span>{t('funding.contributors.privacyNote')}</span>
	</p>
</div>
