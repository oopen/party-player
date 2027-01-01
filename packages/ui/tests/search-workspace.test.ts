import { describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import QualityBadge from '../src/lib/components/QualityBadge.svelte';
import SearchResultRow from '../src/lib/components/SearchResultRow.svelte';
import SearchWorkspace from '../src/lib/components/SearchWorkspace.svelte';
import type { SearchResultLike } from '@party-player/shared';

const track = (overrides: Partial<SearchResultLike> = {}): SearchResultLike => ({
	provider: 'youtube',
	source_id: 'yt-1',
	title: 'One More Time',
	artist: 'Daft Punk',
	duration_secs: 320,
	...overrides
});

describe('QualityBadge', () => {
	it('renders color-coded accessible quality labels with details', () => {
		const { container, unmount } = render(QualityBadge, {
			props: {
				quality: { tier: 'lossless', codec: 'flac', bit_depth: 24, sample_rate_hz: 96000 }
			}
		});
		expect(screen.getByText('FLAC · 24-bit · 96 kHz')).toBeInTheDocument();
		const badge = container.querySelector('[data-quality-level]');
		expect(badge).toHaveAttribute('data-quality-level', 'green');
		expect(badge).toHaveClass('text-emerald-100');
		expect(badge).toHaveAttribute('title');
		expect(screen.getByLabelText(/Audio quality: FLAC · 24-bit · 96 kHz/)).toBeInTheDocument();
		unmount();

		const { container: redContainer, unmount: unmountRed } = render(QualityBadge, {
			props: { quality: { codec: 'aac', bitrate_kbps: 64 } }
		});
		expect(screen.getByText('AAC · 64 kbps')).toBeInTheDocument();
		expect(redContainer.querySelector('[data-quality-level]')).toHaveAttribute(
			'data-quality-level',
			'red'
		);
		expect(redContainer.querySelector('[data-quality-level]')).toHaveClass('text-rose-100');
		unmountRed();

		const { container: unknownContainer } = render(QualityBadge, {
			props: { quality: {}, label: 'Unknown format' }
		});
		expect(screen.getByText('Unknown format')).toBeInTheDocument();
		expect(unknownContainer.querySelector('[data-quality-level]')).toHaveAttribute(
			'data-quality-level',
			'unknown'
		);
	});

	it('supports loading and unavailable states', () => {
		const { unmount } = render(QualityBadge, { props: { loading: true } });
		expect(screen.getByLabelText('Checking audio quality')).toBeInTheDocument();
		unmount();

		render(QualityBadge, { props: { unavailable: true, showUnavailable: true } });
		expect(screen.getByLabelText('Quality unavailable')).toBeInTheDocument();
	});
});

describe('SearchResultRow', () => {
	it('renders one quality badge and keeps queue/artist interactions', async () => {
		const user = userEvent.setup();
		const onAdd = vi.fn();
		const onArtistClick = vi.fn();
		const { container } = render(SearchResultRow, {
			props: {
				item: track(),
				quality: { codec: 'opus', bitrate_kbps: 160 },
				qualityLabel: 'ignored fallback',
				onAdd,
				onArtistClick
			}
		});
		expect(screen.getByText('Opus · 160 kbps')).toBeInTheDocument();
		expect(screen.queryByText('ignored fallback')).not.toBeInTheDocument();
		expect(container.querySelectorAll('[data-quality-level]')).toHaveLength(1);
		await user.click(screen.getByRole('button', { name: 'View tracks by Daft Punk' }));
		expect(onArtistClick).toHaveBeenCalledWith('Daft Punk');
		await user.click(screen.getByRole('button', { name: /Add One More Time to the queue/ }));
		expect(onAdd).toHaveBeenCalledWith(expect.objectContaining({ source_id: 'yt-1' }));
	});

	it('uses fallback labels and hides queue actions in read-only mode', () => {
		const { container: fallbackContainer, unmount } = render(SearchResultRow, {
			props: { item: track({ quality: null }), qualityLabel: 'MP3 · 128 kbps' }
		});
		expect(screen.getByText('MP3 · 128 kbps')).toBeInTheDocument();
		expect(fallbackContainer.querySelectorAll('[data-quality-level]')).toHaveLength(1);
		unmount();

		render(SearchResultRow, {
			props: { item: track(), quality: { codec: 'flac' }, readOnly: true }
		});
		expect(screen.queryByRole('button', { name: /queue/i })).not.toBeInTheDocument();
		expect(screen.getByText('FLAC')).toBeInTheDocument();
	});

	it('allows queuing host local library results', async () => {
		const user = userEvent.setup();
		const onAdd = vi.fn();
		render(SearchResultRow, {
			props: {
				item: track({
					provider: 'local',
					source_id: 'local-track-1',
					title: 'Host Local Song',
					local: true,
					origin: 'folder',
					cached: false
				}),
				onAdd
			}
		});
		const button = screen.getByRole('button', { name: /Add Host Local Song to the queue/i });
		expect(button).toBeEnabled();
		await user.click(button);
		expect(onAdd).toHaveBeenCalledWith(
			expect.objectContaining({ provider: 'local', source_id: 'local-track-1' })
		);
	});
});

describe('SearchWorkspace', () => {
	it('filters provider chips, shows artist filter state and groups albums', async () => {
		const user = userEvent.setup();
		const onProviderFilterChange = vi.fn();
		const onClearArtistFilter = vi.fn();
		const items = [
			track({ source_id: '1', title: 'Track 1', album: 'Discovery', year: 2001 }),
			track({ source_id: '2', title: 'Track 2', album: 'Discovery', year: 2001 }),
			track({ source_id: '3', title: 'Single', provider: 'soundcloud' })
		];
		render(SearchWorkspace, {
			props: {
				input: 'daft punk',
				query: 'daft punk',
				status: 'ready',
				items,
				artistFilter: 'Daft Punk',
				onProviderFilterChange,
				onClearArtistFilter
			}
		});
		expect(screen.getByRole('heading', { name: 'Results for Daft Punk' })).toBeInTheDocument();
		expect(screen.getByRole('button', { name: /Discovery/ })).toBeInTheDocument();
		expect(screen.getByText('2 tracks')).toBeInTheDocument();
		await user.click(screen.getByRole('button', { name: 'YouTube' }));
		expect(onProviderFilterChange).toHaveBeenCalledWith('youtube');
		await user.click(screen.getByRole('button', { name: 'Remove artist filter: Daft Punk' }));
		expect(onClearArtistFilter).toHaveBeenCalled();
	});

	it('shows a URL hint row when a supported media link is detected', () => {
		render(SearchWorkspace, {
			props: {
				input: 'https://youtu.be/dQw4w9WgXcQ',
				query: '',
				status: 'idle',
				items: []
			}
		});
		expect(screen.getByText('YouTube link detected')).toBeInTheDocument();
		expect(screen.getByText('https://www.youtube.com/watch?v=dQw4w9WgXcQ')).toBeInTheDocument();
		expect(
			screen.getByText('Link resolution is not available in this view yet.')
		).toBeInTheDocument();
	});

	it('supports loading more and omits guest actions in read-only mode', async () => {
		const user = userEvent.setup();
		const onLoadMore = vi.fn();
		const { unmount } = render(SearchWorkspace, {
			props: {
				query: 'daft',
				status: 'ready',
				items: [track()],
				nextCursor: 'cursor-2',
				onLoadMore
			}
		});
		await user.click(screen.getByRole('button', { name: 'Load more search results' }));
		expect(onLoadMore).toHaveBeenCalled();
		unmount();

		render(SearchWorkspace, {
			props: {
				query: 'daft',
				status: 'ready',
				items: [track({ quality: { codec: 'flac', bit_depth: 24, sample_rate_hz: 96000 } })],
				onAdd: vi.fn(),
				readOnly: true
			}
		});
		expect(screen.getByRole('combobox')).toBeDisabled();
		expect(screen.queryByRole('button', { name: /queue/i })).not.toBeInTheDocument();
		expect(screen.getByText('FLAC · 24-bit · 96 kHz')).toBeInTheDocument();
	});
});
