import { canonicalizeIp, type RelayFamily } from './hash';

export type DetectionProviderId = 'ipify' | 'icanhazip' | 'seeip' | 'ipify-auto';
export type DetectionProviderFormat = 'json' | 'text';

export interface DetectionProvider {
	readonly id: DetectionProviderId;
	readonly host: string;
	readonly url: string;
	readonly format: DetectionProviderFormat;
}

export const DETECTION_PROVIDERS: {
	readonly ipv4: readonly DetectionProvider[];
	readonly ipv6: readonly DetectionProvider[];
	readonly auto: DetectionProvider;
} = {
	ipv4: [
		{
			id: 'ipify',
			host: 'api.ipify.org',
			url: 'https://api.ipify.org?format=json',
			format: 'json'
		},
		{
			id: 'icanhazip',
			host: 'ipv4.icanhazip.com',
			url: 'https://ipv4.icanhazip.com',
			format: 'text'
		},
		{
			id: 'seeip',
			host: 'ipv4.seeip.org',
			url: 'https://ipv4.seeip.org/jsonip',
			format: 'json'
		}
	],
	ipv6: [
		{
			id: 'ipify',
			host: 'api6.ipify.org',
			url: 'https://api6.ipify.org?format=json',
			format: 'json'
		},
		{
			id: 'icanhazip',
			host: 'ipv6.icanhazip.com',
			url: 'https://ipv6.icanhazip.com',
			format: 'text'
		},
		{
			id: 'seeip',
			host: 'ipv6.seeip.org',
			url: 'https://ipv6.seeip.org/jsonip',
			format: 'json'
		}
	],
	auto: {
		id: 'ipify-auto',
		host: 'api64.ipify.org',
		url: 'https://api64.ipify.org?format=json',
		format: 'json'
	}
};

export const RELAY_DETECTION_HOSTS = [
	'api.ipify.org',
	'api64.ipify.org',
	'api6.ipify.org',
	'ipv4.icanhazip.com',
	'ipv6.icanhazip.com',
	'ipv4.seeip.org',
	'ipv6.seeip.org'
] as const;

export interface DetectionHttpResponse {
	readonly ok?: boolean;
	readonly status?: number;
	text(): Promise<string>;
}

export type DetectionFetchInit = {
	signal: AbortSignal;
	credentials: 'omit';
	cache: 'no-store';
};

export type DetectionFetch = (
	url: string,
	init: DetectionFetchInit
) => Promise<DetectionHttpResponse>;

export type FamilyDetectionResult =
	| { family: RelayFamily; detected: true; provider: DetectionProviderId; rawIp: string }
	| { family: RelayFamily; detected: false; error: string };

export interface EgressDetectionResult {
	ipv4: FamilyDetectionResult;
	ipv6: FamilyDetectionResult;
}

const MAX_DETECTION_BODY_LENGTH = 1024;

type DetectionClockInput = number | (() => number);

function resolveClock(now: DetectionClockInput): () => number {
	if (typeof now === 'function') return now;
	if (typeof now === 'number' && Number.isFinite(now)) return () => now;
	return Date.now;
}

function extractDetectedIpCandidate(body: string): string | null {
	if (typeof body !== 'string') return null;
	const trimmed = body.trim();
	if (!trimmed || trimmed.length > MAX_DETECTION_BODY_LENGTH) return null;

	if (trimmed.startsWith('{')) {
		let parsed: unknown;
		try {
			parsed = JSON.parse(trimmed);
		} catch {
			return null;
		}
		if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) return null;
		const ip = (parsed as Record<string, unknown>).ip;
		return typeof ip === 'string' && ip.trim().length > 0 ? ip : null;
	}

	return trimmed;
}

/** Parses a JSON `{"ip":"..."}` or plain-text detection response for a family. */
export function parseDetectedIp(body: string, family: RelayFamily): string | null {
	const candidate = extractDetectedIpCandidate(body);
	if (candidate === null) return null;
	return canonicalizeIp(candidate, family);
}

function parseDetectedIpAny(body: string): { family: RelayFamily; rawIp: string } | null {
	const candidate = extractDetectedIpCandidate(body);
	if (candidate === null) return null;
	const ipv4 = canonicalizeIp(candidate, 'ipv4');
	if (ipv4 !== null) return { family: 'ipv4', rawIp: ipv4 };
	const ipv6 = canonicalizeIp(candidate, 'ipv6');
	if (ipv6 !== null) return { family: 'ipv6', rawIp: ipv6 };
	return null;
}

type ProviderBodyResult = { ok: true; body: string } | { ok: false; error: string };

async function fetchProviderBody(
	url: string,
	fetchImpl: DetectionFetch,
	timeoutMs: number,
	now: () => number
): Promise<ProviderBodyResult> {
	const controller = new AbortController();
	const startedAt = now();
	const deadline = startedAt + Math.max(0, timeoutMs);
	let timedOut = false;
	let timer: ReturnType<typeof setTimeout> | null = null;

	const timeoutPromise = new Promise<never>((_, reject) => {
		const remaining = Math.max(0, deadline - now());
		timer = setTimeout(() => {
			timedOut = true;
			controller.abort();
			reject(new Error('detection timeout'));
		}, remaining);
	});

	try {
		const fetchPromise = Promise.resolve().then(() =>
			fetchImpl(url, { signal: controller.signal, credentials: 'omit', cache: 'no-store' })
		);
		fetchPromise.catch(() => undefined);
		const response = await Promise.race([fetchPromise, timeoutPromise]);
		if (response.ok === false || (typeof response.status === 'number' && response.status >= 400)) {
			return { ok: false, error: 'http error' };
		}
		const bodyPromise = Promise.resolve().then(() => response.text());
		bodyPromise.catch(() => undefined);
		const body = await Promise.race([bodyPromise, timeoutPromise]);
		if (typeof body !== 'string') return { ok: false, error: 'invalid response' };
		return { ok: true, body };
	} catch {
		if (timedOut) return { ok: false, error: 'timeout' };
		return { ok: false, error: 'request failed' };
	} finally {
		if (timer !== null) clearTimeout(timer);
	}
}

async function detectFamilyFromProvider(
	family: RelayFamily,
	provider: DetectionProvider,
	fetchImpl: DetectionFetch,
	timeoutMs: number,
	now: () => number
): Promise<
	| { family: RelayFamily; detected: true; provider: DetectionProviderId; rawIp: string }
	| { error: string }
> {
	const result = await fetchProviderBody(provider.url, fetchImpl, timeoutMs, now);
	if (!result.ok) return { error: result.error };
	const rawIp = parseDetectedIp(result.body, family);
	if (rawIp === null) return { error: 'invalid response' };
	return { family, detected: true, provider: provider.id, rawIp };
}

/**
 * Detects a single egress family by trying the ordered providers sequentially.
 * Raw addresses stay in memory and are never logged or included in errors.
 */
export async function detectEgressFamily(
	family: RelayFamily,
	fetchImpl: DetectionFetch,
	timeoutMs = 2500,
	now: DetectionClockInput = Date.now
): Promise<FamilyDetectionResult> {
	const clock = resolveClock(now);
	const providers = DETECTION_PROVIDERS[family];
	let lastError = 'no providers configured';
	for (const provider of providers) {
		const attempt = await detectFamilyFromProvider(family, provider, fetchImpl, timeoutMs, clock);
		if ('rawIp' in attempt) return attempt;
		lastError = attempt.error;
	}
	return { family, detected: false, error: `detection failed: ${lastError}` };
}

async function detectAutoFallback(
	fetchImpl: DetectionFetch,
	timeoutMs: number,
	now: () => number
): Promise<FamilyDetectionResult | null> {
	const provider = DETECTION_PROVIDERS.auto;
	const result = await fetchProviderBody(provider.url, fetchImpl, timeoutMs, now);
	if (!result.ok) return null;
	const parsed = parseDetectedIpAny(result.body);
	if (!parsed) return null;
	return {
		family: parsed.family,
		detected: true,
		provider: provider.id,
		rawIp: parsed.rawIp
	};
}

/**
 * Detects IPv4 and IPv6 concurrently. If both family-specific chains fail, tries
 * the api64 auto provider once and assigns the detected family from the address.
 */
export async function detectEgress(
	fetchImpl: DetectionFetch,
	timeoutMs = 2500,
	now: DetectionClockInput = Date.now
): Promise<EgressDetectionResult> {
	const clock = resolveClock(now);
	const [ipv4, ipv6] = await Promise.all([
		detectEgressFamily('ipv4', fetchImpl, timeoutMs, clock),
		detectEgressFamily('ipv6', fetchImpl, timeoutMs, clock)
	]);
	if (ipv4.detected || ipv6.detected) return { ipv4, ipv6 };

	const auto = await detectAutoFallback(fetchImpl, timeoutMs, clock);
	if (auto && auto.detected) {
		return auto.family === 'ipv4' ? { ipv4: auto, ipv6 } : { ipv4, ipv6: auto };
	}
	return { ipv4, ipv6 };
}
