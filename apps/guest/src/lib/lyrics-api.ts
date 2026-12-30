import { parseLyrics, type GuestLyrics } from '@party-player/shared';

export type FetchLyricsResult =
	{ status: 'ok'; data: GuestLyrics } | { status: 'not_found' | 'error' | 'unauthorized' };

async function readJson(response: Response): Promise<unknown> {
	try {
		return (await response.json()) as unknown;
	} catch {
		return null;
	}
}

/**
 * Read-only lyrics lookup used exclusively by the TV Screen entry. The guest app does not
 * import this module, so the TV lyrics endpoint never enters the guest bundle.
 */
export async function fetchLyricsCurrent(): Promise<FetchLyricsResult> {
	try {
		const response = await fetch('/api/lyrics/current', {
			method: 'GET',
			credentials: 'same-origin',
			headers: { Accept: 'application/json' },
			cache: 'no-store'
		});
		if (response.status === 401) return { status: 'unauthorized' };
		if (response.status === 404) return { status: 'not_found' };
		if (!response.ok) return { status: 'error' };
		const lyrics = parseLyrics(await readJson(response));
		return lyrics ? { status: 'ok', data: lyrics } : { status: 'error' };
	} catch {
		return { status: 'error' };
	}
}
