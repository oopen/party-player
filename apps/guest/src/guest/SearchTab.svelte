<script lang="ts">
	import { SearchWorkspace, type SearchFieldSuggestion } from '@party-player/ui';
	import type { GuestSearchItem, QualityInfoLike, SearchResultLike } from '@party-player/shared';
	import type { GuestController } from '../lib/guest-state.svelte';

	let { controller }: { controller: GuestController } = $props();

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

	function qualityFor(item: SearchResultLike): QualityInfoLike | null {
		return controller.qualityFor(item as GuestSearchItem);
	}

	function qualityLabelFor(item: SearchResultLike): string {
		return controller.qualityLabelFor(item as GuestSearchItem);
	}

	function qualityLoadingFor(item: SearchResultLike): boolean {
		return controller.qualityLoadingFor(item as GuestSearchItem);
	}

	function queueStateFor(item: SearchResultLike) {
		return controller.queueStateFor(item as GuestSearchItem);
	}

	function handleSuggestionSelect(_suggestion: SearchFieldSuggestion, index: number) {
		const selected = controller.suggestions[index];
		if (selected) controller.chooseSuggestion(selected);
	}
</script>

<SearchWorkspace
	bind:input={controller.searchInput}
	bind:suggestionsOpen={controller.suggestionsOpen}
	bind:suggestActive={controller.suggestActive}
	query={search.query}
	status={search.status}
	items={search.items}
	nextCursor={search.nextCursor}
	error={search.error}
	errorScope={search.errorScope}
	cursorExpired={search.cursorExpired}
	loadingMore={search.loadingMore}
	notice={controller.searchNotice}
	suggestions={suggestionOptions}
	providerFilter={controller.providerFilter}
	artistFilter={controller.artistFilter}
	artistFilterProvider={controller.artistFilterProvider}
	durationFilterEnabled={controller.durationFilterEnabled}
	durationFilterMinutes={controller.durationFilterMinutes}
	autoLoadMore={controller.sessionReady}
	{qualityFor}
	{qualityLabelFor}
	{qualityLoadingFor}
	{queueStateFor}
	onInput={(value) => controller.handleSearchInput(value)}
	onSubmit={(query) => controller.submitSearch(query)}
	onClear={() => controller.resetSearch()}
	onSuggestionSelect={handleSuggestionSelect}
	onProviderFilterChange={(filter) => controller.setProviderFilter(filter)}
	onClearArtistFilter={() => controller.clearArtistFilter(true)}
	onArtistClick={(artist) => controller.openArtist(artist)}
	onAdd={(item) => {
		void controller.queueItem(item as GuestSearchItem);
	}}
	urlResolving={controller.urlResolving}
	urlError={controller.urlError}
	onResolveUrl={(detected) => void controller.resolveUrl(detected.url)}
	onLoadMore={() => controller.loadMoreSearch()}
	onRetry={() => controller.retrySearch()}
/>
