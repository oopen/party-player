import { describe, expect, it } from 'vitest';
import {
	compositeSearchKey,
	dedupeResults,
	mergeSearchResults,
	normalizeQuery,
	normalizeSuggestions,
	normalizeText,
	resultIdentity,
	resultSources,
	searchKey,
	groupSearchResultRows,
	type SearchResultLike
} from '../src/search/normalize';
import {
	createInitialSearchState,
	createSearchController,
	searchReducer,
	type SearchPageResult,
	type SearchRequest,
	type SearchState
} from '../src/search/pagination';

const base = (overrides: Partial<SearchResultLike> = {}): SearchResultLike => ({
	provider: 'youtube',
	source_id: 'abc123',
	title: 'One More Time',
	artist: 'Daft Punk',
	duration_secs: 320,
	...overrides
});

describe('search normalization', () => {
	it('normalizes accents, punctuation, casing and noisy title suffixes', () => {
		expect(normalizeText('  Daft Punk — One More Time (Official Video) ')).toBe(
			'daft punk one more time'
		);
		expect(normalizeText('Édith Piaf - La Vie en rose [Remastered 2011]')).toBe(
			'edith piaf la vie en rose'
		);
		expect(normalizeText('Song - Radio Edit', { stripRemix: false })).toBe('song radio edit');
		expect(normalizeText('Song - Radio Edit')).toBe('song');
		expect(normalizeQuery('  hello   world  ')).toBe('hello world');
	});

	it('builds deterministic keys and positions the primary source first', () => {
		expect(searchKey('youtube', 'abc')).toBe('youtube:abc');
		expect(searchKey(base())).toBe('youtube:abc123');
		const item = base({
			merge_key: 'merged:1',
			sources: [
				{ provider: 'soundcloud', source_id: '123', cached: true },
				{ provider: 'youtube', source_id: 'abc123', cached: false }
			],
			quality: { tier: 'lossless', codec: 'flac' }
		});
		expect(resultIdentity(item)).toBe('merged:1');
		const sources = resultSources(item);
		expect(sources[0]?.provider).toBe('youtube');
		expect(sources[1]?.provider).toBe('soundcloud');
	});

	it('dedupes pages by merge identity, source key and normalized title/artist/duration', () => {
		const existing = [base()];
		const incoming = [
			base({ provider: 'soundcloud', source_id: '999', merge_key: '' }),
			base({ provider: 'youtube', source_id: 'other', title: 'One More Time (Official Audio)' })
		];
		const merged = mergeSearchResults(existing, incoming);
		expect(merged.added).toBe(0);
		expect(merged.items).toHaveLength(1);

		const fresh = base({
			provider: 'soundcloud',
			source_id: '555',
			title: 'Aerodynamic',
			artist: 'Daft Punk'
		});
		const result = dedupeResults([fresh], existing);
		expect(result.added).toBe(1);
		expect(result.items).toHaveLength(2);
		expect(compositeSearchKey(fresh)).toBe('aerodynamic|daft punk|320');
	});

	it('groups album rows only when two tracks share album and artist', () => {
		const rows = groupSearchResultRows([
			base({ title: 'Track 1', album: 'Discovery', year: 2001 }),
			base({ title: 'Track 2', source_id: 'def456', album: 'Discovery', year: 2001 }),
			base({ title: 'Single', source_id: 'ghi789' })
		]);
		expect(rows[0]?.kind).toBe('album');
		expect(rows[0]?.items).toHaveLength(2);
		expect(rows[1]?.kind).toBe('track');
	});

	it('normalizes suggestions from strings and structured payloads', () => {
		const suggestions = normalizeSuggestions({
			suggestions: [
				'daft punk',
				{ kind: 'artist', text: 'Daft Punk', provider: 'youtube' },
				{ kind: 'artist', artist: 'Daft Punk' },
				{ text: 'aerodynamic' }
			]
		});
		expect(suggestions).toHaveLength(3);
		expect(suggestions[0]?.kind).toBe('query');
		expect(suggestions[1]?.kind).toBe('artist');
		expect(suggestions[2]?.text).toBe('aerodynamic');
	});
});

describe('search reducer', () => {
	it('resets on submit and ignores stale generations', () => {
		let state = createInitialSearchState<SearchResultLike>();
		state = searchReducer(state, { type: 'submit', query: 'one' });
		expect(state.status).toBe('loading');
		expect(state.generation).toBe(1);
		const stale = state.generation;
		state = searchReducer(state, { type: 'submit', query: 'two' });
		expect(state.generation).toBe(2);
		const afterStale = searchReducer(state, {
			type: 'pageLoaded',
			generation: stale,
			results: [base()],
			nextCursor: 'c2',
			append: false
		});
		expect(afterStale).toBe(state);
		const loaded = searchReducer(state, {
			type: 'pageLoaded',
			generation: 2,
			results: [base()],
			nextCursor: 'c2',
			append: false
		});
		expect(loaded.status).toBe('ready');
		expect(loaded.items).toHaveLength(1);
		expect(loaded.nextCursor).toBe('c2');
	});

	it('dedupes repeated cursors and preserves cursor on failed append', () => {
		let state = createInitialSearchState<SearchResultLike>();
		state = searchReducer(state, { type: 'submit', query: 'daft' });
		state = searchReducer(state, {
			type: 'pageLoaded',
			generation: state.generation,
			results: [base()],
			nextCursor: 'cursor-2',
			append: false
		});
		state = searchReducer(state, { type: 'loadMore' });
		expect(state.loadingMore).toBe(true);
		expect(state.status).toBe('loading_more');
		const failed = searchReducer(state, {
			type: 'pageFailed',
			generation: state.generation,
			error: 'boom',
			append: true
		});
		expect(failed.loadingMore).toBe(false);
		expect(failed.nextCursor).toBe('cursor-2');
		expect(failed.errorScope).toBe('more');
		expect(failed.error).toBe('boom');

		const repeated = searchReducer(searchReducer(failed, { type: 'loadMore' }), {
			type: 'pageLoaded',
			generation: state.generation,
			results: [base({ source_id: 'other' }), base()],
			nextCursor: 'cursor-2',
			append: true,
			requestCursor: 'cursor-2'
		});
		expect(repeated.items).toHaveLength(2);
		expect(repeated.nextCursor).toBeNull();
		expect(repeated.lastAdded).toBe(1);
	});

	it('supports cursor expiry state and retry', () => {
		let state: SearchState<SearchResultLike> = createInitialSearchState();
		state = searchReducer(state, { type: 'submit', query: 'daft' });
		state = searchReducer(state, {
			type: 'pageLoaded',
			generation: state.generation,
			results: [base()],
			nextCursor: 'c2',
			append: false
		});
		state = searchReducer(state, { type: 'loadMore' });
		state = searchReducer(state, {
			type: 'pageFailed',
			generation: state.generation,
			error: 'expired',
			append: true,
			cursorExpired: true
		});
		expect(state.cursorExpired).toBe(true);
		expect(state.nextCursor).toBeNull();
	});
});

describe('search controller', () => {
	it('keeps the latest query wins and forwards valid pagination', async () => {
		const requests: SearchRequest[] = [];
		let resolveFirst: ((page: SearchPageResult<SearchResultLike>) => void) | null = null;
		const pending = new Promise<SearchPageResult<SearchResultLike>>((resolve) => {
			resolveFirst = resolve;
		});
		const controller = createSearchController<SearchResultLike>({
			merge: mergeSearchResults,
			search: async (request) => {
				requests.push(request);
				if (request.query === 'first') return pending;
				if (request.query === 'second') {
					if (request.cursor === 'p2') {
						return {
							results: [base({ source_id: 'third', title: 'Aerodynamic' })],
							nextCursor: null
						};
					}
					return {
						results: [base({ source_id: 'second' })],
						nextCursor: 'p2',
						artistFilter: request.artist
					};
				}
				return {
					results: [base({ source_id: 'third' })],
					nextCursor: null
				};
			}
		});
		const first = controller.submit('first');
		await controller.submit('second');
		resolveFirst?.({ results: [base()], nextCursor: 'p1' });
		await first;
		const state = controller.getState();
		expect(state.query).toBe('second');
		expect(state.items.map((item) => item.source_id)).toEqual(['second']);
		expect(state.nextCursor).toBe('p2');

		await controller.loadMore();
		expect(controller.getState().items.map((item) => item.source_id)).toEqual(['second', 'third']);
		expect(controller.getState().nextCursor).toBeNull();
		expect(requests.length).toBeGreaterThanOrEqual(3);
	});

	it('retries initial errors by issuing a new generation', async () => {
		let attempts = 0;
		const controller = createSearchController<SearchResultLike>({
			search: async () => {
				attempts += 1;
				if (attempts === 1) throw new Error('offline');
				return { results: [base()], nextCursor: null };
			}
		});
		await controller.submit('daft');
		expect(controller.getState().status).toBe('error');
		await controller.retry();
		expect(controller.getState().status).toBe('ready');
		expect(controller.getState().items).toHaveLength(1);
	});
});
