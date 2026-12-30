import {
	normalizeQuery,
	resultIdentity,
	resultKey,
	resultSources,
	searchKey,
	type SearchResultLike
} from './normalize';

export type SearchStatus = 'idle' | 'loading' | 'loading_more' | 'ready' | 'error';
export type SearchErrorScope = 'initial' | 'more' | null;

export interface SearchState<T> {
	query: string;
	artist: string | null;
	status: SearchStatus;
	items: T[];
	nextCursor: string | null;
	error: string | null;
	errorScope: SearchErrorScope;
	cursorExpired: boolean;
	generation: number;
	loadingMore: boolean;
	retryCount: number;
	seenCursors: string[];
	lastAdded: number;
}

export interface SearchMerge<T> {
	items: T[];
	added: number;
}

export interface SearchReducerOptions<T> {
	merge?: (existing: readonly T[], incoming: readonly T[]) => SearchMerge<T>;
}

export interface SearchSubmitAction {
	type: 'submit';
	query: string;
	artist?: string | null;
}

export interface SearchLoadMoreAction {
	type: 'loadMore';
}

export interface SearchPageLoadedAction<T> {
	type: 'pageLoaded';
	generation: number;
	results: T[];
	nextCursor: string | null;
	append: boolean;
	requestCursor?: string | null;
	artistFilter?: string | null;
}

export interface SearchPageFailedAction {
	type: 'pageFailed';
	generation: number;
	error: string;
	append: boolean;
	cursorExpired?: boolean;
}

export interface SearchResetAction {
	type: 'reset';
}

export interface SearchCancelAction {
	type: 'cancel';
}

export type SearchAction<T> =
	| SearchSubmitAction
	| SearchLoadMoreAction
	| SearchPageLoadedAction<T>
	| SearchPageFailedAction
	| SearchResetAction
	| SearchCancelAction;

const MAX_RETRIES = 3;

function defaultMerge<T>(existing: readonly T[], incoming: readonly T[]): SearchMerge<T> {
	if (!existing.every(isSearchResultLike) || !incoming.every(isSearchResultLike)) {
		return { items: [...existing, ...incoming], added: incoming.length };
	}
	const existingResults = existing as readonly SearchResultLike[];
	const incomingResults = incoming as readonly SearchResultLike[];
	const seenIdentities = new Set<string>();
	const seenSources = new Set<string>();
	const items: T[] = [...existing];
	const seed = (item: SearchResultLike) => {
		seenIdentities.add(resultIdentity(item));
		seenSources.add(resultKey(item));
		for (const source of resultSources(item)) {
			seenSources.add(searchKey(source.provider, source.source_id));
		}
	};
	for (const item of existingResults) seed(item);
	let added = 0;
	for (const item of incomingResults) {
		const identity = resultIdentity(item);
		const sourceKey = resultKey(item);
		if (seenIdentities.has(identity) || seenSources.has(sourceKey)) continue;
		seed(item);
		items.push(item as T);
		added += 1;
	}
	return { items, added };
}

function isSearchResultLike(item: unknown): item is SearchResultLike {
	return Boolean(
		item && typeof item === 'object' && 'provider' in item && 'source_id' in item && 'title' in item
	);
}

export function createInitialSearchState<T>(): SearchState<T> {
	return {
		query: '',
		artist: null,
		status: 'idle',
		items: [],
		nextCursor: null,
		error: null,
		errorScope: null,
		cursorExpired: false,
		generation: 0,
		loadingMore: false,
		retryCount: 0,
		seenCursors: [],
		lastAdded: 0
	};
}

/**
 * UI-agnostic search pagination reducer. Generation tokens guarantee latest-query-wins:
 * any response whose generation no longer matches is ignored. Cursor dedupe guards against
 * repeated cursors (including a server echoing the current cursor) and failed pages preserve
 * the next cursor so retry/load-more stays available.
 */
export function searchReducer<T>(
	state: SearchState<T>,
	action: SearchAction<T>,
	options: SearchReducerOptions<T> = {}
): SearchState<T> {
	const merge = options.merge ?? defaultMerge<T>;

	switch (action.type) {
		case 'submit': {
			const query = normalizeQuery(action.query);
			const artist = action.artist ? normalizeQuery(action.artist) || null : null;
			return {
				...createInitialSearchState<T>(),
				query,
				artist,
				status: query ? 'loading' : 'idle',
				generation: state.generation + 1
			};
		}
		case 'loadMore': {
			if (
				!state.query ||
				!state.nextCursor ||
				state.loadingMore ||
				state.status === 'loading' ||
				state.status === 'error'
			) {
				return state;
			}
			return {
				...state,
				status: 'loading_more',
				loadingMore: true,
				error: null,
				errorScope: null
			};
		}
		case 'pageLoaded': {
			if (action.generation !== state.generation) return state;
			const requestCursor = action.requestCursor ?? null;
			const added = merge(state.items, action.results);
			const mergedItems = action.append ? added.items : merge([], action.results).items;
			const countAdded = action.append ? added.added : merge([], action.results).added;
			const seenCursors = [...state.seenCursors];
			if (action.append && requestCursor) {
				if (!seenCursors.includes(requestCursor)) seenCursors.push(requestCursor);
			}
			let nextCursor = action.nextCursor ?? null;
			if (
				nextCursor &&
				(requestCursor && nextCursor === requestCursor ? true : seenCursors.includes(nextCursor))
			) {
				nextCursor = null;
			}
			return {
				...state,
				status: 'ready',
				items: mergedItems,
				nextCursor,
				error: null,
				errorScope: null,
				cursorExpired: false,
				loadingMore: false,
				retryCount: 0,
				seenCursors,
				lastAdded: countAdded,
				artist: action.artistFilter ?? state.artist
			};
		}
		case 'pageFailed': {
			if (action.generation !== state.generation) return state;
			if (!action.append) {
				return {
					...state,
					status: 'error',
					error: action.error,
					errorScope: 'initial',
					cursorExpired: Boolean(action.cursorExpired),
					loadingMore: false,
					nextCursor: null,
					retryCount: state.retryCount + 1
				};
			}
			if (action.cursorExpired) {
				return {
					...state,
					status: state.items.length > 0 ? 'ready' : 'error',
					error: action.error,
					errorScope: 'more',
					cursorExpired: true,
					loadingMore: false,
					nextCursor: null,
					retryCount: state.retryCount + 1
				};
			}
			return {
				...state,
				status: state.items.length > 0 ? 'ready' : 'error',
				error: action.error,
				errorScope: 'more',
				cursorExpired: false,
				loadingMore: false,
				retryCount: Math.min(state.retryCount + 1, MAX_RETRIES)
			};
		}
		case 'cancel': {
			return {
				...state,
				status: state.items.length > 0 ? 'ready' : 'idle',
				loadingMore: false,
				generation: state.generation + 1
			};
		}
		case 'reset':
			return {
				...createInitialSearchState<T>(),
				generation: state.generation + 1
			};
		default:
			return state;
	}
}

export interface SearchPageResult<T> {
	results: T[];
	nextCursor?: string | null;
	artistFilter?: string | null;
	cursorExpired?: boolean;
}

export interface SearchRequest {
	query: string;
	artist: string | null;
	cursor: string | null;
	signal: AbortSignal;
	generation: number;
}

export interface SearchControllerOptions<T> {
	search(request: SearchRequest): Promise<SearchPageResult<T>>;
	merge?: (existing: readonly T[], incoming: readonly T[]) => SearchMerge<T>;
	onStateChange?(state: SearchState<T>): void;
}

export interface SearchController<T> {
	getState(): SearchState<T>;
	subscribe(listener: (state: SearchState<T>) => void): () => void;
	submit(query: string, artist?: string | null): Promise<void>;
	loadMore(): Promise<void>;
	retry(): Promise<void>;
	cancel(): void;
	reset(): void;
	dispatch(action: SearchAction<T>): void;
}

function errorText(error: unknown): string {
	if (typeof error === 'string') return error;
	if (error instanceof Error && error.message) return error.message;
	return 'Search failed';
}

/**
 * Imperative controller around `searchReducer` handling aborting, latest-query-wins races,
 * cursor pagination and retry. Works in browsers and Node (via AbortController).
 */
export function createSearchController<T>(
	options: SearchControllerOptions<T>
): SearchController<T> {
	let state = createInitialSearchState<T>();
	const listeners = new Set<(state: SearchState<T>) => void>();
	let activeController: AbortController | null = null;

	function emit() {
		options.onStateChange?.(state);
		for (const listener of listeners) listener(state);
	}

	function dispatch(action: SearchAction<T>) {
		const next = searchReducer(state, action, { merge: options.merge });
		if (next !== state) {
			state = next;
			emit();
		}
	}

	function cancelActive() {
		activeController?.abort();
		activeController = null;
	}

	async function submit(query: string, artist: string | null = null) {
		const normalized = normalizeQuery(query);
		if (!normalized) {
			cancelActive();
			dispatch({ type: 'reset' });
			return;
		}
		cancelActive();
		const controller = new AbortController();
		activeController = controller;
		dispatch({ type: 'submit', query: normalized, artist });
		const generation = state.generation;
		try {
			const page = await options.search({
				query: state.query,
				artist: state.artist,
				cursor: null,
				signal: controller.signal,
				generation
			});
			if (generation !== state.generation || controller.signal.aborted) return;
			dispatch({
				type: 'pageLoaded',
				generation,
				results: page.results ?? [],
				nextCursor: page.nextCursor ?? null,
				append: false,
				artistFilter: page.artistFilter
			});
		} catch (error) {
			if (generation !== state.generation || controller.signal.aborted) return;
			dispatch({
				type: 'pageFailed',
				generation,
				error: errorText(error),
				append: false,
				cursorExpired: Boolean((error as { cursorExpired?: boolean } | null)?.cursorExpired)
			});
		} finally {
			if (activeController === controller) activeController = null;
		}
	}

	async function loadMore() {
		if (
			!state.query ||
			!state.nextCursor ||
			state.loadingMore ||
			state.status === 'loading' ||
			state.status === 'error'
		) {
			return;
		}
		const controller = new AbortController();
		activeController = controller;
		const generation = state.generation;
		const cursor = state.nextCursor;
		const query = state.query;
		const artist = state.artist;
		dispatch({ type: 'loadMore' });
		try {
			const page = await options.search({
				query,
				artist,
				cursor,
				signal: controller.signal,
				generation
			});
			if (generation !== state.generation || controller.signal.aborted) return;
			dispatch({
				type: 'pageLoaded',
				generation,
				results: page.results ?? [],
				nextCursor: page.nextCursor ?? null,
				append: true,
				requestCursor: cursor,
				artistFilter: page.artistFilter
			});
		} catch (error) {
			if (generation !== state.generation || controller.signal.aborted) return;
			dispatch({
				type: 'pageFailed',
				generation,
				error: errorText(error),
				append: true,
				cursorExpired: Boolean((error as { cursorExpired?: boolean } | null)?.cursorExpired)
			});
		} finally {
			if (activeController === controller) activeController = null;
		}
	}

	async function retry() {
		if (state.items.length === 0 && state.query) {
			await submit(state.query, state.artist);
			return;
		}
		if (state.nextCursor || state.cursorExpired) {
			if (state.cursorExpired) {
				await submit(state.query, state.artist);
				return;
			}
			await loadMore();
		}
	}

	function cancel() {
		cancelActive();
		dispatch({ type: 'cancel' });
	}

	function reset() {
		cancelActive();
		dispatch({ type: 'reset' });
	}

	return {
		getState: () => state,
		subscribe(listener) {
			listeners.add(listener);
			return () => listeners.delete(listener);
		},
		submit,
		loadMore,
		retry,
		cancel,
		reset,
		dispatch
	};
}
