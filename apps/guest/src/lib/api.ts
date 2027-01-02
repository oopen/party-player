import {
	parseErrorResponse,
	parseInvite,
	parseMe,
	parsePlayback,
	parsePresence,
	parseQualityResponse,
	parseRelayJobResponse,
	parseRelayUploadAck,
	relayChunkHeaders,
	parseSearchResponse,
	parseSessionResponse,
	parseSnapshot,
	parseSuggestions,
	parseSync,
	type GuestInviteView,
	type GuestPlaybackView,
	type GuestPresence,
	type GuestQualityResponse,
	type GuestRelayStatusRequest,
	type GuestRelayStatusResponse,
	type GuestSearchItem,
	type GuestSearchResponse,
	type GuestSuggestion,
	type GuestSyncView,
	type PartySnapshot,
	type RelayFamily,
	type RelayJob,
	type RelayUploadAck
} from '@party-player/shared';

export class GuestApiError extends Error {
	status: number;
	code: string | null;
	cursorExpired: boolean;
	unauthorized: boolean;

	constructor(message: string, options: { status?: number; code?: string | null } = {}) {
		super(message);
		this.name = 'GuestApiError';
		this.status = options.status ?? 0;
		this.code = options.code ?? null;
		this.cursorExpired = this.status === 409 || this.code === 'cursor_expired';
		this.unauthorized = this.status === 401;
	}
}

export type FetchStateResult =
	{ status: 'ok'; data: PartySnapshot } | { status: 'unauthorized' } | { status: 'error' };

export type FetchMeResult = {
	status: 'ok' | 'unauthorized' | 'error';
	participant: string | null;
};

const JSON_HEADERS = { Accept: 'application/json' } as const;

async function readJson(response: Response): Promise<unknown> {
	try {
		return (await response.json()) as unknown;
	} catch {
		return null;
	}
}

export async function fetchState(): Promise<FetchStateResult> {
	try {
		const response = await fetch('/api/state', {
			method: 'GET',
			credentials: 'same-origin',
			headers: JSON_HEADERS,
			cache: 'no-store'
		});
		if (response.status === 401) return { status: 'unauthorized' };
		if (!response.ok) return { status: 'error' };
		const snapshot = parseSnapshot(await readJson(response));
		return snapshot ? { status: 'ok', data: snapshot } : { status: 'error' };
	} catch {
		return { status: 'error' };
	}
}

export async function fetchMe(): Promise<FetchMeResult> {
	try {
		const response = await fetch('/api/me', {
			method: 'GET',
			credentials: 'same-origin',
			headers: JSON_HEADERS,
			cache: 'no-store'
		});
		if (response.status === 401) return { status: 'unauthorized', participant: null };
		if (!response.ok) return { status: 'error', participant: null };
		return { status: 'ok', participant: parseMe(await readJson(response)).participant };
	} catch {
		return { status: 'error', participant: null };
	}
}

export async function exchangeInviteToken(token: string): Promise<Response> {
	return fetch('/api/session', {
		method: 'POST',
		credentials: 'same-origin',
		headers: { ...JSON_HEADERS, 'Content-Type': 'application/json' },
		body: JSON.stringify({ token })
	});
}

export async function fetchSync(): Promise<
	| { status: 'ok'; data: GuestSyncView }
	| { status: 'unauthorized' | 'error' | 'rate_limited'; retryAfterMs?: number }
> {
	try {
		const response = await fetch('/api/sync', {
			method: 'GET',
			credentials: 'same-origin',
			headers: JSON_HEADERS,
			cache: 'no-store'
		});
		if (response.status === 401) return { status: 'unauthorized' };
		if (response.status === 429) {
			return { status: 'rate_limited', retryAfterMs: parseRetryAfterMs(response) };
		}
		if (!response.ok) return { status: 'error' };
		const data = parseSync(await readJson(response));
		return data ? { status: 'ok', data } : { status: 'error' };
	} catch {
		return { status: 'error' };
	}
}

export async function fetchPlayback(): Promise<
	{ status: 'ok'; data: GuestPlaybackView } | { status: 'unauthorized' | 'error' }
> {
	try {
		const response = await fetch('/api/playback', {
			method: 'GET',
			credentials: 'same-origin',
			headers: JSON_HEADERS,
			cache: 'no-store'
		});
		if (response.status === 401) return { status: 'unauthorized' };
		if (!response.ok) return { status: 'error' };
		const data = parsePlayback(await readJson(response));
		return data ? { status: 'ok', data } : { status: 'error' };
	} catch {
		return { status: 'error' };
	}
}

export async function fetchPresence(): Promise<
	{ status: 'ok'; data: GuestPresence[] } | { status: 'unauthorized' | 'error' }
> {
	try {
		const response = await fetch('/api/presence', {
			method: 'GET',
			credentials: 'same-origin',
			headers: JSON_HEADERS,
			cache: 'no-store'
		});
		if (response.status === 401) return { status: 'unauthorized' };
		if (!response.ok) return { status: 'error' };
		return { status: 'ok', data: parsePresence(await readJson(response)) };
	} catch {
		return { status: 'error' };
	}
}

export async function fetchInvite(): Promise<GuestInviteView | null> {
	try {
		const response = await fetch('/api/invite', {
			method: 'GET',
			credentials: 'same-origin',
			headers: JSON_HEADERS,
			cache: 'no-store'
		});
		if (!response.ok) return null;
		return parseInvite(await readJson(response));
	} catch {
		return null;
	}
}

export function parseRetryAfterMs(response: Response): number {
	const header = response.headers.get('Retry-After');
	if (!header) return 0;
	const trimmed = header.trim();
	const seconds = Number(trimmed);
	if (Number.isFinite(seconds) && seconds >= 0) return Math.round(seconds * 1000);
	const date = Date.parse(trimmed);
	if (!Number.isNaN(date)) return Math.max(0, date - Date.now());
	return 0;
}

async function throwForResponse(response: Response, fallback: string): Promise<never> {
	const data = parseErrorResponse(await readJson(response));
	const message =
		response.status === 429
			? 'busy'
			: response.status >= 500
				? fallback
				: data.error && data.error !== 'Request failed'
					? data.error
					: fallback;
	throw new GuestApiError(message, { status: response.status, code: data.code });
}

export async function searchGuest(
	payload: { query: string; cursor?: string | null; artist?: string | null },
	signal?: AbortSignal
): Promise<GuestSearchResponse> {
	const body: Record<string, string> = { query: payload.query };
	if (payload.cursor) body.cursor = payload.cursor;
	if (payload.artist) body.artist = payload.artist;
	const response = await fetch('/api/search', {
		method: 'POST',
		credentials: 'same-origin',
		signal,
		headers: { ...JSON_HEADERS, 'Content-Type': 'application/json' },
		body: JSON.stringify(body)
	});
	if (!response.ok) await throwForResponse(response, 'search_failed');
	return parseSearchResponse(await readJson(response));
}

export async function resolveGuestUrl(
	url: string,
	signal?: AbortSignal
): Promise<GuestSearchItem | null> {
	const response = await fetch('/api/resolve-url', {
		method: 'POST',
		credentials: 'same-origin',
		signal,
		headers: { ...JSON_HEADERS, 'Content-Type': 'application/json' },
		body: JSON.stringify({ url })
	});
	if (!response.ok) await throwForResponse(response, 'url_resolve_failed');
	const parsed = parseSearchResponse(await readJson(response));
	return parsed.results[0] ?? null;
}

export async function suggestGuest(query: string): Promise<GuestSuggestion[]> {
	const response = await fetch('/api/suggest', {
		method: 'POST',
		credentials: 'same-origin',
		headers: { ...JSON_HEADERS, 'Content-Type': 'application/json' },
		body: JSON.stringify({ query })
	});
	if (!response.ok) await throwForResponse(response, 'suggest_failed');
	return parseSuggestions(await readJson(response));
}

export async function qualityGuest(
	items: Array<{ provider: string; source_id: string }>
): Promise<GuestQualityResponse> {
	const response = await fetch('/api/quality', {
		method: 'POST',
		credentials: 'same-origin',
		headers: { ...JSON_HEADERS, 'Content-Type': 'application/json' },
		body: JSON.stringify({ items })
	});
	if (!response.ok) await throwForResponse(response, 'quality_failed');
	return parseQualityResponse(await readJson(response));
}

export function parseSessionOk(raw: unknown): boolean {
	return parseSessionResponse(raw).ok;
}

function parsePromptFamilies(raw: unknown): RelayFamily[] | null {
	if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
	const prompt = (raw as Record<string, unknown>).prompt_families;
	if (!Array.isArray(prompt)) return null;
	const families: RelayFamily[] = [];
	for (const value of prompt) {
		if (value !== 'ipv4' && value !== 'ipv6') continue;
		if (!families.includes(value)) families.push(value);
	}
	return families;
}

export async function reportRelayStatus(
	payload: GuestRelayStatusRequest
): Promise<GuestRelayStatusResponse | null> {
	try {
		const response = await fetch('/api/relay/status', {
			method: 'POST',
			credentials: 'same-origin',
			headers: { ...JSON_HEADERS, 'Content-Type': 'application/json' },
			cache: 'no-store',
			body: JSON.stringify({ lanes: payload.lanes })
		});
		if (!response.ok) return null;
		const promptFamilies = parsePromptFamilies(await readJson(response));
		if (!promptFamilies) return null;
		return { prompt_families: promptFamilies };
	} catch {
		return null;
	}
}

export async function fetchNextRelayJob(signal?: AbortSignal): Promise<RelayJob | null> {
	try {
		const response = await fetch('/api/relay/job', {
			method: 'GET',
			credentials: 'same-origin',
			headers: JSON_HEADERS,
			cache: 'no-store',
			signal
		});
		if (!response.ok) return null;
		return parseRelayJobResponse(await readJson(response));
	} catch {
		return null;
	}
}

export async function uploadRelayChunk(
	job: Pick<RelayJob, 'jobId' | 'relayDeviceId' | 'signature'>,
	sequence: number,
	offset: number,
	data: Uint8Array,
	totalBytes: number | undefined,
	signal?: AbortSignal
): Promise<RelayUploadAck | null> {
	try {
		const headers = relayChunkHeaders(
			{ jobId: job.jobId, relayDeviceId: job.relayDeviceId, sequence, offset },
			job.signature,
			totalBytes
		);
		const response = await fetch('/api/relay/upload', {
			method: 'POST',
			credentials: 'same-origin',
			cache: 'no-store',
			redirect: 'error',
			signal,
			headers: {
				...headers,
				'Content-Type': 'application/octet-stream',
				Accept: 'application/json'
			},
			body: data as unknown as BodyInit
		});
		if (!response.ok) return null;
		return parseRelayUploadAck(await readJson(response));
	} catch {
		return null;
	}
}
