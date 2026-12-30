<script lang="ts">
	import { ChevronDown, ExternalLink, Search as SearchIcon } from '@lucide/svelte';
	import {
		detectMediaUrl,
		groupSearchResultRows,
		normalizeDurationFilterMinutes,
		providerLabel,
		resultIdentity,
		searchProviderCounts,
		searchResultVisibility,
		type SearchProviderFilter,
		type SearchResultLike
	} from '@party-player/shared';
	import { useI18n } from '../i18n/svelte.svelte';
	import { cn } from '../utils';
	import type { SearchFieldSuggestion, SearchWorkspaceProps } from '../types';
	import Button from './Button.svelte';
	import Chip from './Chip.svelte';
	import EmptyState from './EmptyState.svelte';
	import SearchField from './SearchField.svelte';
	import SearchResultRow from './SearchResultRow.svelte';
	import Skeleton from './Skeleton.svelte';
	import TrackArtwork from './TrackArtwork.svelte';
	import TrackStatusBadges from './TrackStatusBadges.svelte';
	import VirtualList from './VirtualList.svelte';

	let {
		query = '',
		input = $bindable(''),
		status = 'idle',
		items = [],
		nextCursor = null,
		error = null,
		errorScope = null,
		cursorExpired = false,
		loadingMore = false,
		notice = null,
		suggestions = [],
		suggestionsOpen = $bindable(false),
		suggestActive = $bindable(-1),
		suggestionLoading = false,
		providerFilter = 'all',
		providerUnavailable = {},
		artistFilter = null,
		artistFilterProvider = null,
		durationFilterEnabled = false,
		durationFilterMinutes = 8,
		qualityFor,
		qualityLabelFor,
		qualityLoadingFor,
		queueStateFor,
		queueDisabled = false,
		detectedUrl = undefined,
		detectUrls = true,
		urlResolving = false,
		urlError = null,
		onResolveUrl,
		readOnly = false,
		autoLoadMore = true,
		compact = false,
		label,
		placeholder,
		submitLabel,
		showSearchField = true,
		showProviderFilters = true,
		class: className = '',
		onInput,
		onSubmit,
		onClear,
		onSuggestionSelect,
		onProviderFilterChange,
		onClearArtistFilter,
		onArtistClick,
		onAdd,
		onLoadMore,
		onRetry,
		rowActions,
		remove
	}: SearchWorkspaceProps = $props();

	const i18n = useI18n();
	const uid = $props.id();
	let sentinelEl: HTMLButtonElement | undefined = $state();
	let collapsedAlbums = $state<Record<string, boolean>>({});

	const normalizedMinutes = $derived(normalizeDurationFilterMinutes(durationFilterMinutes));
	const visibility = $derived(
		searchResultVisibility(items, {
			provider: providerFilter,
			durationFilterEnabled,
			durationFilterMinutes: normalizedMinutes
		})
	);
	const visibleItems = $derived(visibility.visible);
	const hiddenCount = $derived(visibility.hidden);
	const providerCounts = $derived(
		searchProviderCounts(items, {
			durationFilterEnabled,
			durationFilterMinutes: normalizedMinutes
		})
	);
	const groupedRows = $derived(groupSearchResultRows(visibleItems));
	const providerOptions = $derived<Array<{ id: SearchProviderFilter; label: string }>>([
		{ id: 'all', label: i18n.t('searchWorkspace.allProviders') },
		{ id: 'youtube', label: providerLabel('youtube') },
		{ id: 'soundcloud', label: providerLabel('soundcloud') }
	]);
	const hasArtistFilter = $derived(Boolean(artistFilter?.trim()));
	const trimmedQuery = $derived(query.trim());
	const showLoadMore = $derived(
		Boolean(nextCursor) ||
			cursorExpired ||
			(status === 'ready' && errorScope === 'more') ||
			(status === 'error' && Boolean(trimmedQuery))
	);
	const loadMoreLabel = $derived.by(() => {
		if (loadingMore) return i18n.t('searchWorkspace.loadingMore');
		if (cursorExpired || errorScope === 'more') return i18n.t('searchWorkspace.loadMoreRetry');
		return i18n.t('searchWorkspace.loadMore');
	});
	const statusMessage = $derived.by(() => {
		if (status === 'loading') return i18n.t('searchWorkspace.searching');
		if (error) return error;
		if (status !== 'ready' || !trimmedQuery) return '';
		if (visibleItems.length === 0 && items.length > 0 && durationFilterEnabled) {
			return i18n.t('searchWorkspace.noResultsFiltered', {
				minutes: normalizedMinutes,
				hidden: hiddenCount
			});
		}
		if (visibleItems.length === 0) return '';
		let message =
			visibleItems.length === 1
				? i18n.t('searchWorkspace.resultsCountOne', { visible: visibleItems.length })
				: i18n.t('searchWorkspace.resultsCount', { visible: visibleItems.length });
		if (hiddenCount > 0) {
			message += ` · ${i18n.t('searchWorkspace.hiddenResults', { hidden: hiddenCount })}`;
		}
		if (nextCursor) message += ` · ${i18n.t('searchWorkspace.scrollForMore')}`;
		return message;
	});
	const detected = $derived.by(() => {
		if (detectedUrl !== undefined) return detectedUrl;
		if (!detectUrls) return null;
		return detectMediaUrl(input.trim() || query.trim());
	});
	const emptyDescription = $derived.by(() => {
		if (durationFilterEnabled && hiddenCount > 0) {
			return i18n.t('searchWorkspace.noResultsFiltered', {
				minutes: normalizedMinutes,
				hidden: hiddenCount
			});
		}
		if (providerFilter !== 'all' && items.length > 0) {
			return i18n.t('searchWorkspace.noProviderResults', {
				provider: providerLabel(providerFilter)
			});
		}
		return i18n.t('searchWorkspace.noResultsHint');
	});

	function albumBodyId(key: string): string {
		return `search-album-${uid}-${key.replace(/[^a-zA-Z0-9_-]/g, '-')}`;
	}

	function toggleAlbum(key: string) {
		collapsedAlbums = { ...collapsedAlbums, [key]: !collapsedAlbums[key] };
	}

	function keyFor(raw: unknown): string {
		return resultIdentity(raw as SearchResultLike);
	}

	function handleSubmit(value: string) {
		if (readOnly) return;
		onSubmit?.(value);
	}

	function handleSuggestionSelect(suggestion: SearchFieldSuggestion, index: number) {
		if (readOnly) return;
		onSuggestionSelect?.(suggestion, index);
	}

	function handleProviderSelect(option: SearchProviderFilter) {
		if (readOnly) return;
		onProviderFilterChange?.(option);
	}

	function isProviderUnavailable(id: SearchProviderFilter): boolean {
		if (id === 'all') return false;
		return Boolean(providerUnavailable[id]);
	}

	function handleLoadMore() {
		if (loadingMore || status === 'loading') return;
		if (cursorExpired || errorScope === 'more' || status === 'error') {
			onRetry?.();
			return;
		}
		onLoadMore?.();
	}

	$effect(() => {
		const sentinel = sentinelEl;
		const canAutoLoad =
			autoLoadMore &&
			Boolean(nextCursor) &&
			status === 'ready' &&
			!loadingMore &&
			!cursorExpired &&
			errorScope !== 'more';
		if (!sentinel || !canAutoLoad) return;
		if (typeof IntersectionObserver !== 'function') return;
		const observer = new IntersectionObserver(
			(entries) => {
				if (entries.some((entry) => entry.isIntersecting)) onLoadMore?.();
			},
			{ root: null, rootMargin: '320px 0px', threshold: 0 }
		);
		observer.observe(sentinel);
		return () => observer.disconnect();
	});
</script>

{#snippet resultRow(item: SearchResultLike, index: number | undefined)}
	<SearchResultRow
		{item}
		{index}
		queueState={queueStateFor ? queueStateFor(item) : 'idle'}
		queueDisabled={queueDisabled || readOnly}
		quality={qualityFor ? qualityFor(item) : item.quality}
		qualityLabel={qualityLabelFor ? qualityLabelFor(item) : ''}
		qualityLoading={qualityLoadingFor ? qualityLoadingFor(item) : false}
		{readOnly}
		onAdd={readOnly ? undefined : onAdd}
		onArtistClick={readOnly ? undefined : onArtistClick}
		rowActions={readOnly ? undefined : rowActions}
		remove={readOnly ? undefined : remove}
	/>
{/snippet}

{#snippet retryAction()}
	{#if onRetry}
		<Button variant="primary" size="sm" onclick={onRetry}>
			{i18n.t('common.retry')}
		</Button>
	{/if}
{/snippet}

<div class={cn('flex flex-col gap-3', compact && 'gap-2', className)}>
	{#if showSearchField}
		<SearchField
			bind:value={input}
			label={label ?? i18n.t('searchWorkspace.label')}
			placeholder={placeholder ?? i18n.t('searchWorkspace.placeholder')}
			loading={suggestionLoading || status === 'loading'}
			showSubmit
			submitLabel={submitLabel ?? i18n.t('searchWorkspace.submit')}
			clearLabel={i18n.t('ui.clearSearch')}
			suggestionsLabel={i18n.t('ui.suggestions')}
			{suggestions}
			bind:open={suggestionsOpen}
			bind:activeIndex={suggestActive}
			disabled={readOnly}
			onInput={(value) => onInput?.(value)}
			onSubmit={handleSubmit}
			onClear={() => onClear?.()}
			onSelect={handleSuggestionSelect}
		/>
	{/if}

	<div class="flex flex-col gap-2">
		{#if showProviderFilters}
			<div
				class="flex flex-wrap items-center gap-1.5"
				role="group"
				aria-label={i18n.t('searchWorkspace.providerGroup')}
			>
				{#each providerOptions as option (option.id)}
					{@const unavailable = isProviderUnavailable(option.id)}
					<Chip
						pressed={providerFilter === option.id && !unavailable}
						disabled={readOnly || unavailable}
						title={unavailable
							? i18n.t('searchWorkspace.providerUnavailable', { provider: option.label })
							: undefined}
						aria-label={unavailable
							? i18n.t('searchWorkspace.providerUnavailable', { provider: option.label })
							: undefined}
						onclick={() => handleProviderSelect(option.id)}
					>
						<span>{option.label}</span>
						{#if unavailable}
							<span class="text-[9px] font-bold tracking-wide uppercase opacity-75">
								{i18n.t('searchWorkspace.unavailable')}
							</span>
						{:else}
							<span class="font-mono text-[10px] tabular-nums opacity-70" aria-hidden="true">
								{providerCounts[option.id]}
							</span>
						{/if}
					</Chip>
				{/each}
				{#if artistFilter}
					<Chip
						pressed={true}
						disabled={readOnly}
						aria-label={i18n.t('discovery.removeArtistFilter', { artist: artistFilter })}
						title={i18n.t('discovery.removeArtistFilter', { artist: artistFilter })}
						onclick={() => {
							if (!readOnly) onClearArtistFilter?.();
						}}
					>
						<span>{i18n.t('discovery.artistChipPrefix')}: {artistFilter}</span>
						{#if artistFilterProvider}
							<span class="text-[10px] opacity-70">
								· {providerLabel(artistFilterProvider)}
							</span>
						{/if}
						<span aria-hidden="true">×</span>
					</Chip>
				{/if}
			</div>
		{/if}

		{#if hasArtistFilter && artistFilter}
			<div
				class="flex flex-wrap items-center gap-2 rounded-2xl border border-fuchsia-300/15 bg-fuchsia-500/[0.06] px-3 py-2"
			>
				<div class="min-w-0 flex-1">
					<h2 class="truncate text-sm font-semibold text-white">
						{i18n.t('discovery.artistResultsTitle', { artist: artistFilter })}
					</h2>
				</div>
				{#if status === 'ready'}
					<span
						class="inline-flex h-6 shrink-0 items-center rounded-full border border-white/[0.08] bg-black/20 px-2 font-mono text-[10px] font-semibold text-white/65 tabular-nums"
					>
						{visibleItems.length === 1
							? i18n.t('searchWorkspace.resultsCountOne', { visible: visibleItems.length })
							: i18n.t('searchWorkspace.resultsCount', { visible: visibleItems.length })}
					</span>
				{/if}
			</div>
		{/if}
	</div>

	{#if detected}
		<div
			class="flex flex-wrap items-center gap-2 rounded-2xl border border-sky-400/20 bg-sky-500/[0.08] px-3 py-2 text-xs text-sky-50"
			role="status"
		>
			<ExternalLink class="h-4 w-4 shrink-0 text-sky-200" aria-hidden="true" />
			<div class="min-w-0 flex-1">
				<p class="font-semibold">
					{i18n.t('searchWorkspace.urlDetected', {
						provider: providerLabel(detected.provider)
					})}
				</p>
				<p class="truncate text-sky-100/70" title={detected.url}>{detected.url}</p>
			</div>
			{#if onResolveUrl && !readOnly}
				<Button
					variant="primary"
					size="sm"
					loading={urlResolving}
					onclick={() => onResolveUrl(detected)}
				>
					{urlResolving
						? i18n.t('searchWorkspace.urlResolving')
						: i18n.t('searchWorkspace.urlResolve')}
				</Button>
			{:else}
				<span class="text-[11px] text-sky-100/65">{i18n.t('searchWorkspace.urlHint')}</span>
			{/if}
		</div>
		{#if urlError}
			<p class="text-xs text-rose-200" role="alert">{urlError}</p>
		{/if}
	{/if}

	{#if notice}
		<p
			class="rounded-xl border border-sky-400/20 bg-sky-500/10 px-3 py-2 text-xs text-sky-100"
			role="status"
		>
			{notice}
		</p>
	{/if}

	<p
		class="min-h-5 text-xs {error ? 'text-rose-200' : 'text-white/50'}"
		role="status"
		aria-live="polite"
	>
		{statusMessage}
	</p>

	{#if status === 'loading' && items.length === 0}
		<div class="flex flex-col gap-2" aria-hidden="true">
			<Skeleton class="h-20 w-full" />
			<Skeleton class="h-20 w-full" />
			<Skeleton class="h-20 w-full" />
		</div>
	{:else if status === 'error' && items.length === 0}
		<EmptyState
			title={i18n.t('errors.searchFailed')}
			description={error ?? i18n.t('errors.network')}
		>
			{#snippet action()}
				{@render retryAction()}
			{/snippet}
		</EmptyState>
	{:else if !trimmedQuery && items.length === 0}
		<EmptyState
			title={i18n.t('searchWorkspace.typeToSearch')}
			description={i18n.t('searchWorkspace.noResultsHint')}
		>
			{#snippet icon()}
				<SearchIcon class="h-7 w-7" aria-hidden="true" />
			{/snippet}
		</EmptyState>
	{:else if visibleItems.length === 0 && status === 'ready'}
		<EmptyState
			title={i18n.t('searchWorkspace.noResults', {
				query: trimmedQuery || artistFilter || ''
			})}
			description={emptyDescription}
		/>
	{:else if visibleItems.length > 40}
		<VirtualList
			items={visibleItems}
			itemHeight={112}
			key={keyFor}
			ariaLabel={i18n.t('searchWorkspace.virtualLabel')}
			viewportClass="h-[52dvh]"
			onEndReached={() => {
				if (nextCursor && status === 'ready' && !loadingMore) onLoadMore?.();
			}}
		>
			{#snippet children(raw: unknown, index: number)}
				{@const item = raw as SearchResultLike}
				{@render resultRow(item, index)}
			{/snippet}
		</VirtualList>
	{:else if visibleItems.length > 0}
		<ul class="flex flex-col gap-2">
			{#each groupedRows as row (row.key)}
				<li>
					{#if row.kind === 'album'}
						{@const collapsed = Boolean(collapsedAlbums[row.key])}
						{@const bodyId = albumBodyId(row.key)}
						<section
							class="rounded-[22px] border border-white/[0.07] bg-white/[0.02] p-1.5 sm:p-2"
							aria-label={i18n.t('discovery.albumHeadingAria', {
								album: row.album,
								artist: row.artist
							})}
						>
							<div class="flex min-w-0 items-center gap-2.5 p-1 sm:gap-3">
								<TrackArtwork
									provider={row.item.provider}
									sourceId={row.item.source_id}
									title={row.album}
									variant="sm"
									class="h-12 w-12 rounded-xl"
								/>
								<div class="min-w-0 flex-1">
									<button
										type="button"
										class="flex max-w-full min-w-0 items-center gap-1.5 rounded-lg text-left focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
										aria-expanded={!collapsed}
										aria-controls={bodyId}
										title={i18n.t('searchWorkspace.albumToggle', { album: row.album })}
										onclick={() => toggleAlbum(row.key)}
									>
										<span class="truncate text-sm font-extrabold tracking-tight text-white">
											{row.album}
										</span>
										<ChevronDown
											class={cn(
												'h-3.5 w-3.5 shrink-0 text-white/45 transition motion-reduce:transition-none',
												!collapsed && 'rotate-180'
											)}
											aria-hidden="true"
										/>
									</button>
									<div
										class="mt-0.5 flex min-w-0 flex-wrap items-center gap-x-1.5 gap-y-0.5 text-[11px] text-white/50"
									>
										{#if row.artist}
											{#if onArtistClick && !readOnly}
												<button
													type="button"
													class="max-w-[14rem] truncate text-fuchsia-200 underline-offset-2 hover:underline focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
													aria-label={i18n.t('discovery.openArtistAria', {
														artist: row.artist
													})}
													onclick={() => onArtistClick(row.artist)}
												>
													{row.artist}
												</button>
											{:else}
												<span class="max-w-[14rem] truncate text-white/65">
													{row.artist}
												</span>
											{/if}
											<span aria-hidden="true" class="text-white/25">·</span>
										{/if}
										<span class="shrink-0">
											{row.items.length === 1
												? i18n.t('discovery.albumTracksOne')
												: i18n.t('discovery.albumTracks', { count: row.items.length })}
										</span>
										{#if row.year != null}
											<span aria-hidden="true" class="text-white/25">·</span>
											<span class="shrink-0 font-mono text-[10px] tabular-nums">
												{row.year}
											</span>
										{/if}
										<TrackStatusBadges
											cached={Boolean(row.item.cached)}
											local={Boolean(
												row.item.local ||
												row.item.origin === 'folder' ||
												row.item.provider === 'local'
											)}
											origin={row.item.origin}
										/>
									</div>
								</div>
							</div>
							{#if !collapsed}
								<div id={bodyId} class="mt-1.5 flex flex-col gap-1.5 sm:mt-2">
									{#each row.items as item (resultIdentity(item))}
										{@render resultRow(item, undefined)}
									{/each}
								</div>
							{/if}
						</section>
					{:else}
						{@render resultRow(row.item, undefined)}
					{/if}
				</li>
			{/each}
		</ul>
	{/if}

	{#if showLoadMore}
		<button
			bind:this={sentinelEl}
			type="button"
			class="inline-flex min-h-11 w-full items-center justify-center rounded-full border border-white/10 bg-white/[0.05] px-4 text-sm font-semibold text-white/80 transition hover:bg-white/[0.09] focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-40 motion-reduce:transition-none"
			disabled={loadingMore || status === 'loading' || (!onLoadMore && !onRetry)}
			aria-label={i18n.t('searchWorkspace.loadMoreAria')}
			aria-busy={loadingMore ? 'true' : 'false'}
			onclick={handleLoadMore}
		>
			{loadMoreLabel}
		</button>
	{/if}
</div>
