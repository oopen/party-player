import { describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import TrackArtwork from '../src/lib/components/TrackArtwork.svelte';
import WaveformProgress from '../src/lib/components/WaveformProgress.svelte';
import SkipVotePanel from '../src/lib/components/SkipVotePanel.svelte';
import NowPlayingDeck from '../src/lib/components/NowPlayingDeck.svelte';
import { artworkUrl, clearArtworkCache } from '../src/lib/artwork-cache';
import DeckFixture from './DeckFixture.svelte';

const playback = {
	playback_id: 'pb-1',
	round: 2,
	participant: 'p2',
	display_name: 'Alice',
	title: 'One More Time',
	provider: 'youtube',
	source_id: 'abc123',
	artist: 'Daft Punk',
	cached: true,
	like_count: 2,
	liked_by: ['p1']
};

describe('media components', () => {
	it('TrackArtwork renders a picture with webp source and gradient fallback', () => {
		clearArtworkCache();
		const { container } = render(TrackArtwork, {
			props: { provider: 'youtube', sourceId: 'abc123', title: 'One More Time' }
		});
		expect(container.querySelector('picture')).toBeInTheDocument();
		expect(container.querySelector('source')).toHaveAttribute('type', 'image/webp');
		const img = container.querySelector('img');
		expect(img).toHaveAttribute('src', '/api/thumbnail/youtube/abc123');
		expect(img).toHaveAttribute('loading', 'lazy');
		expect(img).toHaveAttribute('decoding', 'async');
		expect(container.textContent).toContain('OT');

		const { container: local } = render(TrackArtwork, {
			props: { provider: 'local', sourceId: 'file-1', title: 'Local Song' }
		});
		expect(local.querySelector('picture')).not.toBeInTheDocument();
		expect(local.textContent).toContain('LS');
		expect(artworkUrl('youtube', 'abc', { size: 'md', format: 'webp' })).toBe(
			'/api/thumbnail/youtube/abc?size=md&format=webp'
		);
		expect(artworkUrl('local', 'abc')).toBe('');
	});

	it('WaveformProgress supports read-only progressbar and keyboard seeking', async () => {
		const user = userEvent.setup();
		const onSeek = vi.fn();
		render(WaveformProgress, {
			props: {
				peaks: [0.2, 0.8, 0.4, 0.9],
				progress: 0.25,
				label: 'Waveform',
				valueText: '1:00 of 4:00'
			}
		});
		const readonly = screen.getByRole('progressbar', { name: 'Waveform' });
		expect(readonly).toHaveAttribute('aria-valuenow', '25');
		expect(readonly).toHaveAttribute('aria-valuetext', '1:00 of 4:00');

		render(WaveformProgress, {
			props: {
				peaks: [0.2, 0.8, 0.4, 0.9],
				progress: 0.25,
				label: 'Seek waveform',
				interactive: true,
				onSeek
			}
		});
		const slider = screen.getByRole('slider', { name: 'Seek waveform' });
		slider.focus();
		await user.keyboard('{ArrowRight}');
		expect(onSeek).toHaveBeenCalledWith(0.3);
		await user.keyboard('{End}');
		expect(onSeek).toHaveBeenCalledWith(1);
	});

	it('SkipVotePanel renders vote state and disables controls after voting', async () => {
		const user = userEvent.setup();
		const onSkip = vi.fn();
		const onVote = vi.fn();
		render(SkipVotePanel, {
			props: {
				playback,
				skip: {
					playback_id: 'pb-1',
					outcome: 'open',
					eligible_voters: 3,
					eligible_participants: ['p1', 'p2', 'p3'],
					yes_votes: 1,
					no_votes: 0,
					votes_cast: 1,
					open: true,
					requested_by_name: 'Bob'
				},
				myVote: null,
				participantId: 'p1',
				isMember: true,
				onSkip,
				onVote
			}
		});
		expect(screen.getByText(/Bob wants to skip/)).toBeInTheDocument();
		expect(screen.queryByRole('button', { name: 'Keep' })).not.toBeInTheDocument();
		await user.click(screen.getByRole('button', { name: 'Skip' }));
		expect(onSkip).toHaveBeenCalled();
		expect(onVote).not.toHaveBeenCalled();
		expect(screen.getByText(/2 of 3 yes needed/)).toBeInTheDocument();
	});

	it('NowPlayingDeck compact/expanded/screen share metadata and keep screen read-only', () => {
		const { unmount } = render(NowPlayingDeck, {
			props: {
				variant: 'compact',
				playback,
				status: {
					playing: true,
					paused: false,
					preparing: false,
					duration_secs: 320,
					position_secs: 32
				},
				onOpen: () => {},
				onLike: () => {},
				onSkip: () => {}
			}
		});
		expect(screen.getByText('One More Time')).toBeInTheDocument();
		expect(screen.getByText(/Proposed by Alice/)).toBeInTheDocument();
		expect(screen.getByRole('button', { name: /Skip/i })).toBeInTheDocument();
		unmount();

		const { unmount: unmountExpanded } = render(DeckFixture, { props: {} });
		expect(screen.getByRole('heading', { name: 'One More Time' })).toBeInTheDocument();
		expect(screen.getByText('Daft Punk')).toBeInTheDocument();
		expect(screen.getByRole('button', { name: 'Host action' })).toBeInTheDocument();
		expect(screen.getByRole('button', { name: /Like this track/i })).toBeInTheDocument();
		unmountExpanded();

		const { container } = render(NowPlayingDeck, {
			props: {
				variant: 'screen',
				playback,
				status: {
					playing: true,
					paused: false,
					preparing: false,
					duration_secs: 320,
					position_secs: 32
				},
				peaks: [0.2, 0.8, 0.5]
			}
		});
		expect(screen.getByRole('heading', { name: 'One More Time' })).toBeInTheDocument();
		expect(container.querySelectorAll('button')).toHaveLength(0);
		expect(screen.getByText(/Skip vote: No vote/)).toBeInTheDocument();
	});

	it('NowPlayingDeck renders explicit idle state', () => {
		render(NowPlayingDeck, { props: { variant: 'expanded', playback: null } });
		expect(screen.getByText('Nothing playing')).toBeInTheDocument();
	});
});
