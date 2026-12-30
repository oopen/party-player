import { normalizeArtistFilter } from '../text';
import { resultMatchesProvider, type SearchResultLike } from './normalize';

export type SearchProviderFilter = 'all' | 'youtube' | 'soundcloud';

export const SEARCH_PROVIDER_FILTERS: readonly SearchProviderFilter[] = [
	'all',
	'youtube',
	'soundcloud'
];

export const DEFAULT_DURATION_FILTER_MINUTES = 8;
export const MAX_DURATION_FILTER_MINUTES = 240;

export function normalizeDurationFilterMinutes(minutes: unknown): number {
	if (typeof minutes !== 'number' || !Number.isFinite(minutes)) {
		return DEFAULT_DURATION_FILTER_MINUTES;
	}
	return Math.max(1, Math.min(MAX_DURATION_FILTER_MINUTES, Math.round(minutes)));
}

export function matchesProviderFilter(
	item: SearchResultLike,
	filter: string | null | undefined
): boolean {
	if (!filter || filter === 'all') return true;
	return resultMatchesProvider(item, filter);
}

/** Matches the existing search duration rule: positive, finite durations strictly below the cap. */
export function matchesDurationFilter(
	item: Pick<SearchResultLike, 'duration_secs'>,
	enabled: boolean,
	minutes: number | null | undefined
): boolean {
	if (!enabled) return true;
	const limit = normalizeDurationFilterMinutes(minutes) * 60;
	return (
		typeof item.duration_secs === 'number' &&
		Number.isFinite(item.duration_secs) &&
		item.duration_secs > 0 &&
		item.duration_secs < limit
	);
}

export function filterSearchResultsByProvider<T extends SearchResultLike>(
	results: readonly T[],
	provider: string | null | undefined
): T[] {
	if (!provider || provider === 'all') return [...results];
	return results.filter((item) => resultMatchesProvider(item, provider));
}

export function filterSearchResultsByDuration<T extends SearchResultLike>(
	results: readonly T[],
	enabled: boolean,
	minutes?: number | null
): T[] {
	if (!enabled) return [...results];
	return results.filter((item) => matchesDurationFilter(item, enabled, minutes));
}

export interface SearchVisibilityOptions {
	provider?: string | null;
	durationFilterEnabled?: boolean;
	durationFilterMinutes?: number | null;
}

export interface SearchVisibility<T extends SearchResultLike> {
	visible: T[];
	durationFiltered: T[];
	hidden: number;
	hiddenByDuration: number;
}

/**
 * Applies duration first and provider second (matching Master's visible result pipeline) while
 * reporting how many rows were hidden by each filter.
 */
export function searchResultVisibility<T extends SearchResultLike>(
	results: readonly T[],
	options: SearchVisibilityOptions = {}
): SearchVisibility<T> {
	const durationFiltered = filterSearchResultsByDuration(
		results,
		Boolean(options.durationFilterEnabled),
		options.durationFilterMinutes
	);
	const visible = filterSearchResultsByProvider(durationFiltered, options.provider);
	return {
		visible,
		durationFiltered,
		hidden: results.length - visible.length,
		hiddenByDuration: results.length - durationFiltered.length
	};
}

export function filterSearchResults<T extends SearchResultLike>(
	results: readonly T[],
	options: SearchVisibilityOptions = {}
): T[] {
	return searchResultVisibility(results, options).visible;
}

export function searchProviderCounts<T extends SearchResultLike>(
	results: readonly T[],
	options: Pick<SearchVisibilityOptions, 'durationFilterEnabled' | 'durationFilterMinutes'> = {}
): Record<SearchProviderFilter, number> {
	const durationFiltered = filterSearchResultsByDuration(
		results,
		Boolean(options.durationFilterEnabled),
		options.durationFilterMinutes
	);
	return {
		all: durationFiltered.length,
		youtube: durationFiltered.filter((item) => resultMatchesProvider(item, 'youtube')).length,
		soundcloud: durationFiltered.filter((item) => resultMatchesProvider(item, 'soundcloud')).length
	};
}

export interface ArtistSelection {
	artist: string | null;
	provider: string | null;
}

/** Normalizes an artist filter and optional provider hint into deterministic selection state. */
export function selectArtistFilter(
	artist: string | null | undefined,
	provider?: string | null
): ArtistSelection {
	const normalizedArtist = normalizeArtistFilter(artist ?? null);
	if (!normalizedArtist) return clearArtistFilter();
	const normalizedProvider = typeof provider === 'string' ? provider.trim().toLowerCase() : '';
	return {
		artist: normalizedArtist,
		provider:
			normalizedProvider === 'youtube' ||
			normalizedProvider === 'soundcloud' ||
			normalizedProvider === 'local'
				? normalizedProvider
				: null
	};
}

export function clearArtistFilter(): ArtistSelection {
	return { artist: null, provider: null };
}

export function hasArtistFilter(selection: ArtistSelection | null | undefined): boolean {
	return Boolean(selection?.artist);
}
