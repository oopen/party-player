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
	'search.placeholder': 'Search a song, artist, or paste a YouTube/SoundCloud link…',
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
	'search.resolvedFromUrl': 'Resolved from link',
	'search.openExternally': 'Open link',
	'search.externalOpenError': "Couldn't open link",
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
	'queue.addToQueueTitle': 'Add to the party queue',
	'queue.emptyTitle': 'The queue is empty',
	'queue.emptyDetail':
		"Guests can propose from their phone, or search a track yourself. It starts automatically once it's first in line.",
	'queue.emptyAutoFillOn':
		'Automatic fill is on — one track is suggested after you start playback and your queue finishes.',
	'queue.emptyAutoFillOff':
		'Automatic fill is off — add a track yourself or enable automatic queue fill.',
	'queue.addAutomatically': 'Add a track automatically',
	'queue.addAutomaticallyBusy': 'Finding a track…',
	'queue.addAutomaticallyAdded': 'Track added automatically',
	'queue.addAutomaticallyError': "Couldn't add a track automatically",
	'queue.sharedUrlError': "Couldn't add shared link",
	'queue.addAutomaticallyUnavailable': 'Available when no track is playing and the queue is empty.',
	'queue.autoFillDisabledTitle': 'Turn on automatic queue fill to add a track automatically.',
	'queue.autoFillToggleLabel': 'Automatic queue fill',
	'queue.autoFillToggleAria': 'Toggle automatic queue fill',
	'queue.autoFillEnableTitle': 'Turn automatic queue fill on',
	'queue.autoFillDisableTitle': 'Turn automatic queue fill off',
	'queue.autoFillStateOn': 'On',
	'queue.autoFillStateOff': 'Off',
	'queue.autoFilledBadge': 'Auto-filled',
	'queue.autoFilledTitle': 'Added automatically when the queue was empty',
	'queue.autoFilledRemoveAria': 'Remove auto-filled track {title} from the queue',
	'queue.autoFillPendingChip': 'Auto-fill pending',
	'queue.autoFillPlayingBadge': 'Auto-filled playback',

	// Sounds library filters, liked state and rich tags (spec 022)
	'sounds.likedOnly': 'Liked only',
	'sounds.likedOnlyToggle': 'Show liked tracks only',
	'sounds.liked': 'Liked',
	'sounds.likeAria': 'Like {title}',
	'sounds.unlikeAria': 'Unlike {title}',
	'sounds.likeCountAria': '{count} likes',
	'sounds.filtersAria': 'Library filters',
	'sounds.activeFilters': 'Active filters',
	'sounds.removeFilter': 'Remove {filter} filter',
	'sounds.clearFilters': 'Clear filters',
	'sounds.searchPlaceholder': 'Search title, artist, album, genre or folder…',
	'sounds.searchAria': 'Search Sounds library',
	'sounds.clearSearchAria': 'Clear library search',
	'sounds.source': 'Source',
	'sounds.style': 'Style',
	'sounds.artist': 'Artist',
	'sounds.album': 'Album',
	'sounds.genre': 'Genre',
	'sounds.format': 'Format',
	'sounds.yearFrom': 'Year from',
	'sounds.yearTo': 'Year to',
	'sounds.sort': 'Sort',
	'sounds.allStyles': 'All styles',
	'sounds.allArtists': 'All artists',
	'sounds.allAlbums': 'All albums',
	'sounds.allGenres': 'All genres',
	'sounds.allFormats': 'All formats',
	'sounds.yearPlaceholder': 'e.g. 1998',
	'sounds.showing': 'Showing {shown} of {total} {tracks}',
	'sounds.trackCountOne': '1 track',
	'sounds.trackCount': '{count} tracks',
	'sounds.loadMore': 'Load more',
	'sounds.loadingMore': 'Loading…',
	'sounds.loadMoreRemaining': 'Load more ({remaining} remaining)',
	'sounds.loadingMoreStatus': 'Loading more tracks…',
	'sounds.loadMoreError': "Couldn't load more tracks: {error}",
	'sounds.queryError': "Couldn't refresh the library view",
	'sounds.retry': 'Try again',
	'sounds.updating': 'Updating…',
	'sounds.noMatches': 'No tracks match these filters',
	'sounds.noMatchesDetail':
		'Try a different search, or clear the filters to see the whole library again.',
	'sounds.fallbackNotice':
		'Server-side library queries are unavailable; showing the local collection snapshot.',
	'sounds.chipQuery': 'Search: {value}',
	'sounds.chipLiked': 'Liked',
	'sounds.chipOrigin': 'Source: {value}',
	'sounds.chipStyle': 'Style: {value}',
	'sounds.chipArtist': 'Artist: {value}',
	'sounds.chipAlbum': 'Album: {value}',
	'sounds.chipGenre': 'Genre: {value}',
	'sounds.chipYear': 'Year: {value}',
	'sounds.chipFormat': 'Format: {value}',
	'sounds.chipSort': 'Sort: {value}',
	'sounds.metadataLabel': 'File metadata',
	'sounds.metadataAlbumArtist': 'Album artist',
	'sounds.metadataTrack': 'Track {track}',
	'sounds.metadataDiscTrack': 'Disc {disc} · Track {track}',

	// Host identity settings (spec 022)
	'settings.host.title': 'Host identity',
	'settings.host.subtitle':
		'Master display name shown on Master, guest and TV surfaces, notifications and audit. The Host badge stays permanently Host.',
	'settings.host.nameLabel': 'Host display name',
	'settings.host.nameHint':
		'Shown wherever the host is mentioned. Must be unique among party members (max 32 characters).',
	'settings.host.namePlaceholder': 'Host',
	'settings.host.preview': 'Preview',
	'settings.host.save': 'Save host name',
	'settings.host.saving': 'Saving…',
	'settings.host.saved': 'Host name updated',
	'settings.host.savedDetail': '{name} · Host',
	'settings.host.errorEmpty': 'Enter a host display name.',
	'settings.host.errorTooLong': 'Host display name must be 32 characters or fewer.',
	'settings.host.errorControl': 'Host identity cannot contain control characters.',
	'settings.host.errorGeneric': "Couldn't update the host identity",
	'settings.host.badgeAria': 'Host badge: {label}',

	// Party runtime controls (spec 044)
	'settings.runtime.newRoom': 'Start new room',
	'settings.runtime.newRoomButtonTitle': 'Remove all guests and clear the Up next queue',
	'settings.runtime.newRoomTitle': 'Start a new room?',
	'settings.runtime.newRoomMessage':
		'All guests will be removed and their sessions revoked, and the Up next queue will be cleared. Your host name, library, likes, history and settings stay.',
	'settings.runtime.newRoomConfirm': 'Start new room',
	'settings.runtime.newRoomToast': 'New room started',
	'settings.runtime.newRoomDetail': 'Guests were removed and the queue was cleared.',
	'settings.runtime.newRoomError': "Couldn't start a new room",

	// Tag reading and DJ analysis policy (spec 034)
	'settings.analysis.title': 'Tag reading & DJ analysis',
	'settings.analysis.subtitle':
		'Tags are read automatically in the background. DJ analysis runs only for the current track and the next two queued tracks.',
	'settings.analysis.pauseBattery': 'Pause tag reading on battery / low power',
	'settings.analysis.pauseBatteryHint':
		'When enabled, tag reading pauses on battery, low battery or power-saver mode. Playback is never paused and on-demand DJ analysis keeps priority.',
	'settings.analysis.powerStatus': 'Tag reading power status',
	'settings.analysis.statusUnavailable': 'Power status is unavailable on this device.',
	'settings.analysis.statusPaused': 'Tag reading is paused: {reason}',
	'settings.analysis.statusPausedDefault': 'Tag reading is paused by the power policy.',
	'settings.analysis.statusPowerSaver': 'Power saver is on — tag reading is paused.',
	'settings.analysis.statusLowBattery': 'Low battery — tag reading is paused.',
	'settings.analysis.statusOnBattery':
		'On battery — tag reading pauses until charging or plugged in.',
	'settings.analysis.statusCharging': 'Charging — tag reading can run in the background.',
	'settings.analysis.statusPluggedIn': 'Plugged in — tag reading can run in the background.',
	'settings.analysis.statusPluggedInPolicyOff':
		'Battery pause is off — tag reading continues while the app is open.',
	'settings.analysis.batteryPercent': '{percent}% battery',
	'settings.analysis.priorityTitle': 'DJ analysis',
	'settings.analysis.priorityText':
		'Runs only for the current track and the next two queued tracks, on demand. There is no full-library background analysis.',
	'settings.analysis.updated': 'Tag reading power policy updated',
	'settings.analysis.updatedEnabled': 'Tag reading now pauses on battery and low power.',
	'settings.analysis.updatedDisabled': 'Tag reading no longer pauses because of battery state.',
	'settings.analysis.error': "Couldn't update the tag reading power policy",

	// Queue auto-fill settings and status (spec 022)
	'settings.autofill.title': 'Automatic queue fill',
	'settings.autofill.subtitle':
		'After you start playback, add one suggested track when your playlist/queue finishes. Separate from Auto-DJ transitions.',
	'settings.autofill.toggle': 'Add music automatically after my queue finishes',
	'settings.autofill.toggleHint':
		'Nothing is added on launch. Once you start playback, fills one track when the queue drains: most-liked artists first, then playback history. Never repeats the last 20 played tracks. A user proposal always wins and removes a pending auto-filled track.',
	'settings.autofill.limits':
		'Limits: 1 track per drain · arms after playback starts · excludes the last 20 played tracks',
	'settings.autofill.addNow': 'Add a track automatically now',
	'settings.autofill.statusTitle': 'Status',
	'settings.autofill.statusPending': 'Auto-filled proposal waiting: {title}',
	'settings.autofill.statusPlaying': 'Auto-filled playback: {title}',
	'settings.autofill.statusEnabled':
		'Enabled — arms after playback starts and fills when the queue finishes.',
	'settings.autofill.statusDisabled': 'Disabled — the queue stays empty when it finishes.',
	'settings.autofill.enabledToast': 'Auto-fill enabled',
	'settings.autofill.disabledToast': 'Auto-fill disabled',
	'settings.autofill.enabledDetail':
		'After you start playback, one track will be proposed when the queue finishes.',
	'settings.autofill.disabledDetail': 'The queue will stay empty when it finishes.',
	'settings.autofill.error': "Couldn't update queue auto-fill",

	// Storage, cache and export/import (spec 022)
	'settings.storage.title': 'Storage & cache',
	'settings.storage.subtitle':
		'Inspect app data usage, clear derived caches, or export/import library data without touching your music files.',
	'settings.storage.refresh': 'Refresh storage',
	'settings.storage.refreshing': 'Refreshing…',
	'settings.storage.loading': 'Measuring storage usage…',
	'settings.storage.unavailable': 'Storage maintenance commands are not available in this build.',
	'settings.storage.error': "Couldn't load storage usage",
	'settings.storage.breakdown': 'Storage breakdown',
	'settings.storage.total': 'Total app data',
	'settings.storage.free': 'Free space',
	'settings.storage.clearTitle': 'Clear derived caches',
	'settings.storage.clearHint':
		'Only derived caches are removed. Local music folders, library metadata and settings are never deleted.',
	'settings.storage.clearConfirmTitle': 'Clear {scope}?',
	'settings.storage.clearConfirmAction': 'Clear cache',
	'settings.storage.clearing': 'Clearing…',
	'settings.storage.cleared': '{scope} cleared',
	'settings.storage.clearedDetail': 'Derived cache cleared. Local music files are untouched.',
	'settings.storage.clearFailed': "Couldn't clear that cache",
	'settings.storage.exportTitle': 'Export library data',
	'settings.storage.exportHint':
		'Saves a versioned JSON backup with collection metadata, analyses, history, likes and notifications. Audio files, settings and secrets are never included.',
	'settings.storage.includePaths': 'Include local folder paths',
	'settings.storage.includePathsHint':
		'Off by default. Paths are host-only and never exposed to guests.',
	'settings.storage.exportAction': 'Export data',
	'settings.storage.exporting': 'Exporting…',
	'settings.storage.exported': 'Library data exported',
	'settings.storage.exportedDetail': 'Saved to {path}',
	'settings.storage.exportCancelled': 'Export cancelled',
	'settings.storage.exportFailed': "Couldn't export library data",
	'settings.storage.importTitle': 'Import library data',
	'settings.storage.importHint':
		'Opens a previously exported JSON backup. Audio files and settings are never modified.',
	'settings.storage.importMerge': 'Import (merge)',
	'settings.storage.importReplace': 'Import (replace)',
	'settings.storage.importing': 'Importing…',
	'settings.storage.importMergeConfirmTitle': 'Import library data in merge mode?',
	'settings.storage.importMergeConfirmMessage':
		'Choose a backup JSON file. Existing tracks are kept, likes are merged and history entries are deduplicated.',
	'settings.storage.importReplaceConfirmTitle': 'Replace library data from a backup?',
	'settings.storage.importReplaceConfirmMessage':
		'Choose a backup JSON file. Collection metadata, analyses, history, likes and notifications are replaced. Audio files and settings are never touched.',
	'settings.storage.importConfirmAction': 'Choose file',
	'settings.storage.imported': 'Library data imported',
	'settings.storage.importedDetail': 'The library was updated from the backup.',
	'settings.storage.importCancelled': 'Import cancelled',
	'settings.storage.importFailed': "Couldn't import library data",
	'settings.storage.scope.audio': 'Audio cache',
	'settings.storage.scope.thumbnails': 'Thumbnails',
	'settings.storage.scope.lyrics': 'Lyrics',
	'settings.storage.scope.models': 'Models',
	'settings.storage.scope.analyses': 'Analyses',
	'settings.storage.scope.waveforms': 'Waveforms',
	'settings.storage.scope.inference_cache': 'Inference cache',
	'settings.storage.scope.all_derived': 'All derived caches',
	'settings.storage.scopeHint.audio':
		'Removes downloaded audio cache files. Cached tracks will need the internet to play again.',
	'settings.storage.scopeHint.thumbnails':
		'Clears cached artwork thumbnails. They will be downloaded again when needed.',
	'settings.storage.scopeHint.lyrics':
		'Clears cached lyrics. They will be fetched again when needed.',
	'settings.storage.scopeHint.models':
		'Removes locally stored analysis models. They will be downloaded and validated again before analysis resumes.',
	'settings.storage.scopeHint.analyses':
		'Clears stored analyses and style tags. Affected tracks return to the analysis queue.',
	'settings.storage.scopeHint.waveforms':
		'Clears stored waveform peaks. Waveforms are recomputed when tracks are analyzed or played.',
	'settings.storage.scopeHint.inference_cache':
		'Clears cached model inference results. Future analyses will run inference again.',
	'settings.storage.scopeHint.all_derived':
		'Clears every derived cache: audio, thumbnails, lyrics, models, analyses, waveforms and inference cache. Local music files and library metadata are never deleted.',

	// Queue notification category (spec 022)
	'notifications.queue.label': 'Queue & auto-fill',
	'notifications.queue.description':
		'Queue-empty notices and auto-fill updates. One concise toast per empty transition.',

	// Funding, support and contributors (spec 025)
	'nav.support': 'Support',
	'nav.contributors': 'Contributors',
	'funding.provider.github_sponsors.label': 'GitHub Sponsors',
	'funding.provider.github_sponsors.description': 'Recurring sponsorship through GitHub Sponsors.',
	'funding.provider.ko_fi.label': 'Ko-fi',
	'funding.provider.ko_fi.description': 'One-time or recurring tip on Ko-fi.',
	'funding.provider.liberapay.label': 'Liberapay',
	'funding.provider.liberapay.description': 'Recurring donation through Liberapay.',
	'funding.provider.open_collective.label': 'Open Collective',
	'funding.provider.open_collective.description': 'Support the project through Open Collective.',
	'funding.provider.buy_me_a_coffee.label': 'Buy Me a Coffee',
	'funding.provider.buy_me_a_coffee.description': 'Buy the maintainers a coffee.',
	'funding.support.eyebrow': 'Support',
	'funding.support.title': 'Support Party Player',
	'funding.support.subtitle':
		'Party Player is free and local-first. If it makes your parties better, you can support development through an official channel below.',
	'funding.support.back': 'Back to workspace',
	'funding.support.channelsHeading': 'Official funding channels',
	'funding.support.channelsPendingTitle': 'Funding accounts are not configured yet',
	'funding.support.channelsPendingBody':
		'No official funding links are active right now. Check back later, or help in non-financial ways below.',
	'funding.support.channelsPendingNote':
		'No placeholder or unverified links are shown while accounts are pending.',
	'funding.support.channelsOpen': 'Open {provider} funding page',
	'funding.support.channelsNote':
		'Links open in your browser. Party Player never tracks clicks or loads funding pages inside the app.',
	'funding.support.contributorsLink': 'Contributors & Sponsors',
	'funding.support.contributorsHint':
		'See the people who contribute time, code, docs, design and public support.',
	'funding.support.otherWaysHeading': 'Other ways to help',
	'funding.support.otherWaysSubtitle':
		'Not everything is financial. Sharing, reporting issues and improving docs help just as much.',
	'funding.support.action.share.title': 'Share Party Player',
	'funding.support.action.share.detail': 'Tell friends, hosts or venues about Party Player.',
	'funding.support.action.share.action': 'Share project link',
	'funding.support.action.star.title': 'Star on GitHub',
	'funding.support.action.star.detail': 'Stars help other hosts discover the project.',
	'funding.support.action.star.action': 'Open repository',
	'funding.support.action.issues.title': 'Report bugs or request features',
	'funding.support.action.issues.detail':
		'Clear reports make Party Player more reliable for everyone.',
	'funding.support.action.issues.action': 'Open issue tracker',
	'funding.support.action.discussions.title': 'Join discussions',
	'funding.support.action.discussions.detail': 'Ask questions and share ideas with other hosts.',
	'funding.support.action.discussions.action': 'Open discussions',
	'funding.support.action.docs.title': 'Improve code, docs or translations',
	'funding.support.action.docs.detail': 'Read the contributor guide to get started.',
	'funding.support.action.docs.action': 'Read contributing guide',
	'funding.support.action.feedback.title': 'Send feedback',
	'funding.support.action.feedback.detail':
		'Open an issue to share how you use Party Player or what could be better.',
	'funding.support.action.feedback.action': 'Share feedback',
	'funding.support.externalAria': 'Opens {label} in your browser',
	'funding.support.shareDone': 'Project link shared.',
	'funding.support.shareCopied': 'Project link copied to the clipboard.',
	'funding.support.shareUnavailable': 'Sharing is unavailable in this browser.',
	'funding.support.shareFailed': 'Could not share the project link.',
	'funding.contributors.eyebrow': 'Community',
	'funding.contributors.title': 'Contributors & Sponsors',
	'funding.contributors.subtitle':
		'Public recognition for people who contribute time, code, documentation, design and support to Party Player.',
	'funding.contributors.back': 'Back to workspace',
	'funding.contributors.backSupport': 'Support Party Player',
	'funding.contributors.privacyNote':
		'Only public, opt-in names and public profile links are shown. Amounts, emails and private sponsorships are never stored or displayed.',
	'funding.contributors.contributorsHeading': 'Contributors',
	'funding.contributors.contributorsEmpty': 'The curated contributor list is empty for now.',
	'funding.contributors.contributorsEmptyHint':
		'Maintainers add public names in the repository; no names are invented.',
	'funding.contributors.supportersHeading': 'Sponsors',
	'funding.contributors.supportersEmpty': 'No public sponsors to show yet.',
	'funding.contributors.supportersEmptyHint':
		'Only supporters who chose public recognition appear here.',
	'funding.contributors.supportersUpdated': 'Public sponsor snapshot updated {date}.',
	'funding.contributors.snapshotFallback':
		'Showing built-in recognition data. The latest public sponsor snapshot could not be read.',
	'funding.contributors.profileLabel': 'Open public profile for {name}',
	'funding.contributors.profileLink': 'Open public profile',
	'funding.prompt.regionLabel': 'Support reminder',
	'funding.prompt.title': 'Enjoying Party Player?',
	'funding.prompt.body':
		'If Party Player makes your parties better, you can support its development. No pressure — this reminder appears occasionally and never during playback or a party.',
	'funding.prompt.support': 'Support',
	'funding.prompt.notNow': 'Not now',
	'funding.prompt.notNowTitle': 'Snooze reminders for 14 days',
	'funding.prompt.optOut': "Don't remind me again",
	'funding.prompt.optOutTitle':
		'Permanently hide support reminders (you can change this later in Settings)',
	'funding.prompt.dismiss': 'Dismiss reminder',
	'settings.support.title': 'Support & reminders',
	'settings.support.subtitle':
		'Support links, contributor recognition and optional reminder controls. Master only; never shown to guests or on the party screen.',
	'settings.support.openSupport': 'Open Support',
	'settings.support.openSupportHint': 'Official funding channels and other ways to help.',
	'settings.support.openContributors': 'Contributors & Sponsors',
	'settings.support.openContributorsHint': 'Public contributor and opt-in sponsor recognition.',
	'settings.support.remindersTitle': 'Support reminders',
	'settings.support.remindersHint':
		'Occasional, discreet reminders can appear on the Master after at least 7 days of use, never during playback or an active party, and at most 3 times in any 30 days.',
	'settings.support.optOutToggle': "Don't remind me again",
	'settings.support.optOutHint':
		'Permanently turns off support reminders on this device. Turn the switch back off to allow them again.',
	'settings.support.remindersEnabled': 'Reminders are enabled.',
	'settings.support.remindersUnavailable':
		'Support reminder controls are unavailable in this build.',
	'settings.support.remindersPending':
		'No funding channel is configured yet, so reminders stay hidden.',
	'settings.support.remindersSnoozed': 'Reminders snoozed until {date}.',
	'settings.support.remindersScheduled': 'Next reminder window opens around {date}.',
	'settings.support.remindersScheduledNoDate': 'No reminder is scheduled right now.',
	'settings.support.remindersGrace': 'Reminders become eligible after 7 days of use.',
	'settings.support.remindersGraceDate':
		'Reminders become eligible after 7 days of use (around {date}).',
	'settings.support.remindersActiveParty': 'Hidden while playback or a party is active.',
	'settings.support.remindersRollingCap':
		'Paused for now because the rolling reminder limit was reached.',
	'settings.support.remindersOptedOut': 'Reminders are permanently turned off.',
	'settings.support.loading': 'Checking support reminder state…',
	'settings.support.privacyNote':
		'Reminder choices are stored only in local settings. Party Player sends no analytics or tracking.',
	'settings.support.updateFailed':
		"Couldn't update support reminder preferences. Try again in a moment.",

	// Collection activity, tag reading, DJ analysis and folder scan status (spec 034)
	'collection.activity.regionLabel': 'Collection activity',
	'collection.activity.openFolders': 'Open music folders',
	'collection.activity.openFoldersTitle': 'Open music folders',
	'collection.activity.pauseTagReading': 'Pause tag reading',
	'collection.activity.resumeTagReading': 'Resume tag reading',
	'collection.activity.stopTagReading': 'Stop tag reading',
	'collection.activity.stopBackground': 'Stop background DJ analysis',
	'collection.activity.pause': 'Pause',
	'collection.activity.resume': 'Resume',
	'collection.activity.stop': 'Stop',
	'collection.activity.scanning': 'Scanning folders · {count}',
	'collection.activity.scanningOne': 'Scanning folder…',
	'collection.activity.scanningPercent': 'Scanning {count} folders · {percent}%',
	'collection.activity.scanningPercentOne': 'Scanning folder · {percent}%',
	'collection.activity.queuedFolders': '{count} folders queued',
	'collection.activity.queuedFoldersOne': '1 folder queued',
	'collection.activity.scanningNames': 'Scanning: {names}',
	'collection.activity.queuedNames': 'Queued: {names}',
	'collection.activity.analyzing': 'Analyzing {count} tracks…',
	'collection.activity.analyzingOne': 'Analyzing current track…',
	'collection.activity.analysisQueued': 'Background DJ analysis · {count} tracks',
	'collection.activity.analysisQueuedOne': 'Background DJ analysis · 1 track',
	'collection.activity.analysisProgress': '{analyzed} DJ-ready of {total} · {percent}%',
	'collection.activity.metadataProgress': 'Reading tags · {probed} of {total}',
	'collection.activity.metadataLabel': 'Library tag reading progress',
	'collection.activity.metadataPending': 'Reading tags…',
	'collection.activity.scanProgressLabel': 'Folder scan progress',
	'collection.activity.analysisProgressLabel': 'DJ analysis progress',
	'collection.activity.indeterminate': 'In progress',
	'collection.activity.pausedLabel': 'Paused',
	'collection.activity.pausedTagReading': 'Tag reading paused',
	'collection.activity.stoppedTagReading': 'Tag reading stopped',
	'collection.activity.pausedPlayback': 'Paused during playback',
	'collection.activity.pausedPower': 'Paused: {reason}',
	'collection.activity.pausedPowerDefault': 'Paused by power policy',
	'collection.folder.queued': 'Queued',
	'collection.folder.scanning': 'Scanning…',
	'collection.folder.scanningPercent': 'Scanning {percent}%',
	'collection.folder.storageInternal': 'Internal storage',
	'collection.folder.storageSd': 'SD card',
	'collection.folder.trackCount': '{count} tracks',
	'collection.folder.trackCountOne': '1 track',
	'collection.folder.analyzed': '{count} DJ-ready',
	'collection.folder.pending': '{count} DJ queued',
	'collection.folder.failed': '{count} analysis failed',
	'collection.folder.metadata': '{probed} tags read',
	'collection.folder.metadataPending': '{count} tags pending',
	'collection.folder.scanFound': '{count} found while scanning…',
	'collection.folder.unanalyzed': '{count} on demand',
	'collection.folder.onDemandHint':
		'DJ analysis runs only for the current track and the next two queued tracks.',
	'collection.sounds.subtitle':
		'Your cached tracks and local music folders, with tags read automatically in the background and DJ analysis on demand for the current and next queued tracks.',
	'collection.empty.hint':
		'Add music folders to scan local files, or play tracks you already cached from YouTube and SoundCloud. Tags are read automatically in the background and DJ analysis runs only for the current and next queued tracks. On Android, folders are read directly through system storage. Nothing is copied or uploaded.',
	'collection.folder.emptyHint':
		'Add folders to scan local audio files. Tags are read automatically in the background and DJ analysis runs only for the current and next queued tracks. On Android, pick a folder through system storage; nothing is copied, and paths stay on this device.',
	'collection.folder.importToastDetail':
		'New tracks are scanned and tags are read in the background. DJ analysis runs on demand for the current and next queued tracks.',
	'collection.folder.addToastDetail':
		'Scanning tracks and reading tags in the background. DJ analysis runs on demand for the current and next queued tracks.',
	'collection.analysis.onDemand': 'DJ analysis runs only when current or queued',
	'collection.analysis.unanalyzedBadge': 'On demand',
	'collection.analysis.readyBadge': 'DJ-ready',
	'collection.analysis.queuedBadge': 'DJ queued',
	'collection.analysis.analyzingBadge': 'Analyzing',
	'collection.analysis.failedBadge': 'Analysis failed',
	'collection.analysis.retryBadge': 'Retry',

	// Followed artists (spec 029)
	'artists.followedTitle': 'Followed artists',
	'artists.followedSubtitle': 'Latest tracks from artists you follow, refreshed daily.',
	'artists.follow': 'Follow',
	'artists.following': 'Following',
	'artists.unfollow': 'Unfollow',
	'artists.followAria': 'Follow {artist}',
	'artists.unfollowAria': 'Unfollow {artist}',
	'artists.followTitle': 'Follow {artist} for daily track updates',
	'artists.followingTitle': 'Following {artist} — click to unfollow',
	'artists.refresh': 'Refresh',
	'artists.refreshing': 'Refreshing…',
	'artists.refreshAria': 'Refresh followed artists',
	'artists.refreshTitle': 'Refresh latest tracks for all followed artists',
	'artists.loading': 'Loading followed artists…',
	'artists.emptyHint':
		'Follow an artist from artist results or the active artist filter to see their latest tracks here.',
	'artists.emptyHintCompact': 'Follow artists to see their latest tracks here.',
	'artists.openArtist': 'Open tracks by {artist}',
	'artists.openArtistTitle': 'Show tracks by {artist}',
	'artists.trackCount': '{count} latest tracks',
	'artists.trackCountOne': '1 latest track',
	'artists.lastRefreshed': 'Updated {date}',
	'artists.neverRefreshed': 'Not refreshed yet',
	'artists.lastError': 'Last refresh failed: {error}',
	'artists.errorStatus': 'Followed artists error: {error}',
	'artists.followedToast': 'Following {artist}',
	'artists.followedToastDetail': 'Latest tracks will appear in Followed artists.',
	'artists.unfollowedToast': 'Unfollowed {artist}',
	'artists.unfollowedToastDetail': '{artist} was removed from Followed artists.',
	'artists.followError': "Couldn't update followed artist",
	'artists.refreshed': 'Followed artists refreshed',
	'artists.refreshedDetail': 'Updated latest tracks for {count} artists.',
	'artists.refreshedDetailOne': 'Updated latest tracks for 1 artist.',
	'artists.refreshError': "Couldn't refresh followed artists"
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
