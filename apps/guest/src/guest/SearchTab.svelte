<script lang="ts">
	import {
		Button,
		Chip,
		EmptyState,
		SearchField,
		SearchResultRow,
		Skeleton,
		VirtualList,
		useI18n,
		type SearchFieldSuggestion
	} from '@party-player/ui';
	import { providerLabel, type GuestSearchItem, type SearchResultLike } from '@party-player/shared';
	import { Search as SearchIcon } from '@lucide/svelte';
	import type { GuestController } from '../lib/guest-state.svelte';

	let { controller }: { controller: GuestController } = $props();
	const i18n = useI18n();

	let sentinelEl: HTMLButtonElement | undefined = $state();

	const search = $derived(controller.searchState);
	const suggestionOptions = $derived<SearchFieldSuggestion[]>(
		controller.suggestions.map((suggestion, index) => ({
			id: `${suggestion.kind}-${index}-${suggestion.text}`,
			label:
				suggestion.kind === 'artist' ? (suggestion.artist ?? suggestion.text) : suggestion.text,
			kind: suggestion.kind,
			artist: suggestion.artist,
			provider: suggestion.provider,
			iconUrl: suggestion.icon_url,
			cached: suggestion.cached,
			local: suggestion.local
		}))
	);

	function matchesProvider(
		item: GuestSearchItem,
		filter: 'all' | 'youtube' | 'soundcloud'
	): boolean {
		if (filter === 'all') return true;
		if (item.provider === filter) return true;
		return Array.isArray(item.sources) && item.sources.some((source) => source.provider === filter);
	}

	function passesDuration(item: GuestSearchItem): boolean {
		if (!controller.durationFilterEnabled) return true;
		const limit = Math.max(1, controller.durationFilterMinutes) * 60;
		return (
			typeof item.duration_secs === 'number' &&
			Number.isFinite(item.duration_secs) &&
			item.duration_secs > 0 &&
			item.duration_secs < limit
		);
	}

	const visibleItems = $derived(
		search.items.filter(
			(item) => matchesProvider(item, controller.providerFilter) && passesDuration(item)
		)
	);
	const hiddenCount = $derived(search.items.length - visibleItems.length);
	const providerOptions = $derived<Array<{ id: 'all' | 'youtube' | 'soundcloud'; label: string }>>([
		{ id: 'all', label: i18n.t('guest.search.allProviders') },
		{ id: 'youtube', label: providerLabel('youtube') },
		{ id: 'soundcloud', label: providerLabel('soundcloud') }
	]);

	const showLoadMore = $derived(
		Boolean(search.nextCursor) ||
			search.cursorExpired ||
			(search.status === 'ready' && search.errorScope === 'more') ||
			(search.status === 'error' && Boolean(search.query))
	);
	const loadMoreLabel = $derived.by(() => {
		if (search.loadingMore) return i18n.t('guest.search.loadingMore');
		if (search.cursorExpired || search.errorScope === 'more') {
			return i18n.t('guest.search.loadMoreRetry');
		}
		return i18n.t('guest.search.loadMore');
	});
	const statusMessage = $derived.by(() => {
		if (search.status === 'loading') return i18n.t('guest.search.searching');
		if (search.error) return search.error;
		if (search.status !== 'ready' || !search.query) return '';
		if (visibleItems.length === 0 && search.items.length > 0 && controller.durationFilterEnabled) {
			return i18n.t('guest.search.noResultsFiltered', {
				minutes: controller.durationFilterMinutes,
				hidden: hiddenCount
			});
		}
		if (visibleItems.length === 0) return '';
		let message =
			visibleItems.length === 1
				? i18n.t('guest.search.resultsCountOne', { visible: visibleItems.length })
				: i18n.t('guest.search.resultsCount', { visible: visibleItems.length });
		if (hiddenCount > 0) {
			message += ` · ${i18n.t('guest.search.hiddenResults', { hidden: hiddenCount })}`;
		}
		if (search.nextCursor) message += ` · ${i18n.t('guest.search.scrollForMore')}`;
		return message;
	});

	$effect(() => {
		const sentinel = sentinelEl;
		const canAutoLoad =
			Boolean(search.nextCursor) &&
			search.status === 'ready' &&
			!search.loadingMore &&
			controller.sessionReady;
		if (!sentinel || !canAutoLoad) return;
		if (typeof IntersectionObserver !== 'function') return;
		const observer = new IntersectionObserver(
			(entries) => {
				if (entries.some((entry) => entry.isIntersecting)) controller.loadMoreSearch();
			},
			{ root: null, rootMargin: '320px 0px', threshold: 0 }
		);
		observer.observe(sentinel);
		return () => observer.disconnect();
	});

	function handleLoadMore() {
		if (search.loadingMore || search.status === 'loading') return;
		if (search.cursorExpired || search.errorScope === 'more' || search.status === 'error') {
			controller.retrySearch();
			return;
		}
		controller.loadMoreSearch();
	}

	function keyFor(raw: unknown): string {
		const item = raw as GuestSearchItem;
		return item.merge_key || `${item.provider}:${item.source_id}`;
	}
</script>

{#snippet resultRow(raw: unknown, index: number)}
	{@const item = raw as GuestSearchItem}
	<SearchResultRow
		{item}
		{index}
		queueState={controller.queueStateFor(item)}
		qualityLabel={controller.qualityLabelFor(item)}
		onAdd={(selected: SearchResultLike) => {
			void controller.queueItem(selected as GuestSearchItem);
		}}
		onArtistClick={(artist: string) => controller.openArtist(artist)}
	/>
{/snippet}

<div class="flex flex-col gap-3">
	<div class="flex flex-col gap-2">
		<SearchField
			label={i18n.t('guest.search.label')}
			placeholder={i18n.t('guest.search.placeholder')}
			value={controller.searchInput}
			loading={search.status === 'loading'}
			showSubmit
			submitLabel={i18n.t('guest.search.button')}
			clearLabel={i18n.t('ui.clearSearch')}
			suggestionsLabel={i18n.t('ui.suggestions')}
			suggestions={suggestionOptions}
			bind:open={controller.suggestionsOpen}
			bind:activeIndex={controller.suggestActive}
			onInput={(value: string) => controller.handleSearchInput(value)}
			onSubmit={(query: string) => controller.submitSearch(query)}
			onClear={() => controller.resetSearch()}
			onSelect={(_suggestion: SearchFieldSuggestion, index: number) => {
				const selected = controller.suggestions[index];
				if (selected) controller.chooseSuggestion(selected);
			}}
		/>
		<div
			class="flex flex-wrap items-center gap-1.5"
			role="group"
			aria-label={i18n.t('guest.search.providerGroup')}
		>
			{#each providerOptions as option (option.id)}
				<Chip
					pressed={controller.providerFilter === option.id}
					onclick={() => controller.setProviderFilter(option.id)}
				>
					{option.label}
				</Chip>
			{/each}
			{#if controller.artistFilter}
				<Chip
					pressed={true}
					aria-label={i18n.t('discovery.removeArtistFilter', { artist: controller.artistFilter })}
					onclick={() => controller.clearArtistFilter(true)}
				>
					<span>{i18n.t('discovery.artistChipPrefix')}: {controller.artistFilter}</span>
					<span aria-hidden="true">×</span>
				</Chip>
			{/if}
		</div>
		{#if controller.artistFilter}
			<h2 class="text-sm font-semibold text-white">
				{i18n.t('discovery.artistResultsTitle', { artist: controller.artistFilter })}
			</h2>
		{/if}
	</div>

	{#if controller.searchNotice}
		<p
			class="rounded-xl border border-sky-400/20 bg-sky-500/10 px-3 py-2 text-xs text-sky-100"
			role="status"
		>
			{controller.searchNotice}
		</p>
	{/if}

	<p
		class="min-h-5 text-xs {search.error ? 'text-rose-200' : 'text-white/50'}"
		role="status"
		aria-live="polite"
	>
		{statusMessage}
	</p>

	{#if search.status === 'loading' && search.items.length === 0}
		<div class="flex flex-col gap-2" aria-hidden="true">
			<Skeleton class="h-20 w-full" />
			<Skeleton class="h-20 w-full" />
			<Skeleton class="h-20 w-full" />
		</div>
	{:else if search.status === 'error' && search.items.length === 0}
		<EmptyState
			title={i18n.t('errors.searchFailed')}
			description={search.error ?? i18n.t('errors.network')}
		>
			{#snippet action()}
				<Button variant="primary" size="sm" onclick={() => controller.retrySearch()}>
					{i18n.t('common.retry')}
				</Button>
			{/snippet}
		</EmptyState>
	{:else if !search.query && search.items.length === 0}
		<EmptyState
			title={i18n.t('guest.search.typeToSearch')}
			description={i18n.t('guest.search.noResultsHint')}
		>
			{#snippet icon()}
				<SearchIcon class="h-7 w-7" aria-hidden="true" />
			{/snippet}
		</EmptyState>
	{:else if visibleItems.length === 0 && search.status === 'ready'}
		<EmptyState
			title={i18n.t('guest.search.noResults', { query: search.query })}
			description={controller.durationFilterEnabled && hiddenCount > 0
				? i18n.t('guest.search.noResultsFiltered', {
						minutes: controller.durationFilterMinutes,
						hidden: hiddenCount
					})
				: i18n.t('guest.search.noResultsHint')}
		/>
	{:else if visibleItems.length > 40}
		<VirtualList
			items={visibleItems}
			itemHeight={112}
			key={keyFor}
			ariaLabel={i18n.t('guest.search.virtualLabel')}
			viewportClass="h-[52dvh]"
			onEndReached={() => controller.loadMoreSearch()}
		>
			{#snippet children(raw: unknown, index: number)}
				{@render resultRow(raw, index)}
			{/snippet}
		</VirtualList>
	{:else if visibleItems.length > 0}
		<ul class="flex flex-col gap-2">
			{#each visibleItems as item, index (keyFor(item))}
				<li>{@render resultRow(item, index)}</li>
			{/each}
		</ul>
	{/if}

	{#if showLoadMore}
		<button
			bind:this={sentinelEl}
			type="button"
			class="inline-flex min-h-11 w-full items-center justify-center rounded-full border border-white/10 bg-white/[0.05] px-4 text-sm font-semibold text-white/80 transition hover:bg-white/[0.09] focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-40 motion-reduce:transition-none"
			disabled={search.loadingMore || search.status === 'loading'}
			aria-label={i18n.t('guest.search.loadMoreAria')}
			aria-busy={search.loadingMore ? 'true' : 'false'}
			onclick={handleLoadMore}
		>
			{loadMoreLabel}
		</button>
	{/if}
</div>
