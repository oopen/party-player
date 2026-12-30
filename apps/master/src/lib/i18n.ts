/**
 * Minimal typed English-source message catalog for Master discovery surfaces.
 *
 * Keys are stable and grouped by prefix so the shared package migration in 024 can
 * move them without touching call sites. `t()` falls back to the key itself when a
 * lookup is missing so a partial/failed catalog never renders `undefined`.
 */
export const messages = {
	// Search workspace and pagination
	'search.eyebrow': 'Search',
	'search.title': 'Search music',
	'search.resultsFor': 'Results for',
	'search.placeholder': 'Search a song, artist or collection…',
	'search.ariaLabel': 'Search music',
	'search.clear': 'Clear search',
	'search.clearTitle': 'Clear search',
	'search.focusHint': 'Focus search (Ctrl/Cmd+K or /)',
	'search.suggestionsLabel': 'Search suggestions',
	'search.recentSearches': 'Recent searches',
	'search.searchFailed': 'Search failed',
	'search.tryAgain': 'Try again',
	'search.searching': 'Searching',
	'search.loadMore': 'Load more',
	'search.loadingMoreButton': 'Loading…',
	'search.loadingMoreStatus': 'Loading more results…',
	'search.autoScrollHint': 'More results load automatically as you scroll.',
	'search.moreAvailable': 'More results are available.',
	'search.loadMoreError': "Couldn't load more results: {error}",
	'search.resultsRefreshed': 'Results refreshed',
	'search.resultsRefreshedDetail':
		'The search session expired and was restarted from the first page.',
	'search.dismissNotice': 'Dismiss notice',
	'search.cursorExpired': 'The search session expired. Use Load more to try again.',
	'search.invalidArtist': "That artist filter isn't valid. Remove it and try again.",
	'search.loadingStatus': 'Searching for {query}…',
	'search.loadingArtistStatus': 'Loading tracks by {artist}…',
	'search.resultsLoaded': '{count} results loaded',
	'search.resultsLoadedOne': '1 result loaded',
	'search.artistResultsEyebrow': 'Artist',
	'search.artistResultsTitle': 'Tracks by {artist}',
	'search.artistResultsLoading': 'Loading tracks by {artist}…',
	'search.artistResultsEmpty': 'No tracks found for {artist}.',
	'search.artistResultsCount': '{count} results',
	'search.artistResultsCountOne': '1 result',
	'search.artistFilterGroup': 'Active artist filter',
	'search.artistFilterHint': 'Only tracks by this artist are shown.',
	'search.filterProviderGroup': 'Filter results by provider',
	'search.providerUnavailable': '{provider} unavailable',
	'search.providerUnavailableTitle': '{provider} is temporarily unavailable',
	'search.showProviderResults': 'Show {provider} results',
	'search.unavailable': 'Unavailable',
	'search.noDurationResults': 'No results under {minutes} min',
	'search.durationHidden':
		'{count} loaded result{s} hidden (longer than {minutes} min or unknown duration).',
	'search.loadMoreOrRaise': 'Load more results or raise the limit.',
	'search.raiseOrDisable': 'Raise the limit or disable the duration filter.',
	'search.noProviderResults': 'No {provider} results loaded',
	'search.tryFilterOrLoadMore': 'Try another filter or load more results.',
	'search.tryAnotherFilter': 'Try another filter.',
	'search.findTitle': 'Find a song for the queue',
	'search.findDetail':
		'Type a song or artist in the search bar above. Suggestions include tracks from your collection, and online results load here from YouTube and SoundCloud.',
	'search.searchTrack': 'Search a track',
	'search.noResults': 'No results',
	'search.noResultsDetail':
		'Nothing matched “{query}”. Try an artist name, a song title or a different vibe.',
	'search.editSearch': 'Edit search',
	'search.searchingAria': 'Searching',

	// Discovery: artists, suggestions, albums, sources
	'discovery.suggestions.artists': 'Artists',
	'discovery.suggestions.collection': 'From your collection',
	'discovery.suggestions.online': 'Search online',
	'discovery.suggestions.artistHint': 'Artist',
	'discovery.suggestions.queryHint': 'Search',
	'discovery.suggestions.queue': 'Queue',
	'discovery.suggestions.artistIcon': 'Artwork for {artist}',
	'discovery.suggestions.providerIcon': '{provider} artist icon',
	'discovery.suggestions.monogram': 'Artist initials for {artist}',
	'discovery.artistLink': 'Open artist {artist}',
	'discovery.artistLinkTitle': 'Show tracks by {artist}',
	'discovery.artistChipPrefix': 'Artist',
	'discovery.artistChipLabel': 'Artist filter: {artist}',
	'discovery.artistChipRemove': 'Remove artist filter {artist}',
	'discovery.artistChipRemoveTitle': 'Remove artist filter',
	'discovery.artistChipApplied': 'Filtering by {artist}',
	'discovery.artistChipRemoved': 'Artist filter removed',
	'discovery.unknownArtist': 'Unknown artist',
	'discovery.albumSection': 'Album {album}',
	'discovery.albumToggle': 'Show or hide tracks from {album}',
	'discovery.albumTrackCount': '{count} tracks',
	'discovery.albumTrackCountOne': '1 track',
	'discovery.sources.label': 'Sources',
	'discovery.sources.select': 'Choose a source to queue for {title}',
	'discovery.sources.use': 'Use {provider} source',
	'discovery.origin.cached': 'Cached offline',
	'discovery.origin.local': 'Local folder',

	// Quality labels
	'quality.codec': '{codec}',
	'quality.codecBitrate': '{codec} {bitrate} kbps',
	'quality.codecContainer': '{codec} {container}',
	'quality.codecBitrateContainer': '{codec} {bitrate} kbps {container}',
	'quality.container': '{container}',
	'quality.containerBitrate': '{container} {bitrate} kbps',
	'quality.bitrate': '{bitrate} kbps',
	'quality.protocol': '{protocol}',
	'quality.protocolCodec': '{protocol} {codec}',
	'quality.protocolCodecBitrate': '{protocol} {codec} {bitrate} kbps',
	'quality.protocolCodecContainer': '{protocol} {codec} {container}',
	'quality.protocolContainer': '{protocol} {container}',
	'quality.protocolContainerBitrate': '{protocol} {container} {bitrate} kbps',
	'quality.protocolBitrate': '{protocol} {bitrate} kbps',
	'quality.lossless': 'Lossless',
	'quality.losslessCodec': '{codec} lossless',
	'quality.losslessContainer': '{container} lossless',
	'quality.loading': 'Checking quality…',
	'quality.loadingAria': 'Checking audio quality',
	'quality.unavailable': 'Quality unavailable',
	'quality.unknown': 'Quality unknown',
	'quality.resolvedLabel': 'Audio quality: {label}',
	'quality.cachedLabel': 'Cached audio quality: {label}',
	'quality.batchResolved': '{count} quality labels updated',

	// Cached/Local badges
	'badges.cached.label': 'Cached',
	'badges.cached.title': 'Audio is already cached on this device',
	'badges.local.label': 'Local',
	'badges.local.title': 'Local folder track',
	'badges.notCached': 'Not cached',
	'badges.notCachedTitle': 'Not cached — needs the internet to replay',
	'badges.groupLabel': 'Track availability',

	// Queue actions and states
	'queue.add': 'Add',
	'queue.adding': 'Adding…',
	'queue.queued': 'Queued',
	'queue.playing': 'Playing',
	'queue.replay': 'Replay',
	'queue.offline': 'Offline',
	'queue.addAria': 'Add {title} to queue',
	'queue.addingAria': 'Adding {title} to the queue',
	'queue.queuedAria': '{title} is already queued',
	'queue.playingAria': '{title} is playing',
	'queue.replayAria': 'Replay {title}',
	'queue.alreadyPlaying': 'Already playing',
	'queue.alreadyQueued': 'Already in the queue',
	'queue.added': 'Added to the queue',
	'queue.couldNotAdd': "Couldn't add that track",
	'queue.couldNotReplay': "Couldn't replay that track",
	'queue.replayAdded': 'Re-added to the queue',
	'queue.offlineReplayTitle': "This track isn't cached",
	'queue.offlineReplayDetail': 'Connect to the internet to replay it.',
	'queue.timeoutTitle': 'Adding took too long',
	'queue.timeoutDetail': 'The track was not confirmed. Check the queue and try again.',
	'queue.missingFile': 'File missing from disk',
	'queue.notCachedOfflineAria': '{title} is not cached — connect to the internet to replay',
	'queue.alreadyQueuedTitle': 'Already in the queue',
	'queue.playingTitle': 'Currently playing',
	'queue.addToQueueTitle': 'Add to the party queue'
} as const;

export type MessageKey = keyof typeof messages;

function interpolate(
	template: string,
	params?: Record<string, string | number | null | undefined>
) {
	if (!params) return template;
	return template.replace(/\{(\w+)\}/g, (_match, name: string) => {
		const value = params[name];
		return value == null ? '' : String(value);
	});
}

/**
 * Looks up an English-source message and interpolates `{name}` placeholders.
 * Unknown keys (for example from an outdated catalog) fall back to the key.
 */
export function t(
	key: MessageKey,
	params?: Record<string, string | number | null | undefined>
): string {
	const catalog = messages as unknown as Record<string, string>;
	const template = catalog[key] ?? key;
	return interpolate(template, params);
}

/** Resolves a message key that may come from dynamic data, with a safe fallback. */
export function hasMessageKey(key: string): key is MessageKey {
	return Object.prototype.hasOwnProperty.call(messages, key);
}
