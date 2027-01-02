import type { ProviderKind } from './eligibility';

export interface RelayJob {
	jobId: string;
	partyInstanceId: string;
	relayDeviceId: string;
	provider: ProviderKind;
	url: string;
	rangeStart: number;
	rangeEndInclusive: number | null;
	maxBytes: number;
	expiresAtSecs: number;
	nonce: string;
	sequence: number;
	createdAtSecs: number;
	signature: string;
}

export interface RelayUploadAck {
	jobId: string;
	sequence: number;
	receivedBytes: number;
	complete: boolean;
}

export interface RelayChunkMeta {
	jobId: string;
	relayDeviceId: string;
	sequence: number;
	offset: number;
}

export interface RelayFetchChunk extends RelayChunkMeta {
	data: Uint8Array;
}

export interface RelayUploadChunkMeta extends RelayChunkMeta {
	byteLength: number;
}

export interface ChunkHeaders {
	'x-relay-job-id': string;
	'x-relay-device-id': string;
	'x-relay-token': string;
	'x-relay-sequence': string;
	'x-relay-offset': string;
	'x-relay-total-size'?: string;
}

export interface RelayChunkRange {
	index: number;
	offset: number;
	endExclusive: number;
	endInclusive: number;
	length: number;
}

export const CHUNK_SIZE_BYTES = 256 * 1024;
export const MAX_RELAY_FILE_BYTES = 512 * 1024 * 1024;

function isPositiveSafeInteger(value: number): boolean {
	return Number.isSafeInteger(value) && value > 0;
}

function isNonNegativeSafeInteger(value: number): boolean {
	return Number.isSafeInteger(value) && value >= 0;
}

/** Number of fixed-size chunks needed to carry `totalBytes` (0 for an empty file). */
export function relayChunkCount(totalBytes: number, chunkSize: number = CHUNK_SIZE_BYTES): number {
	if (!isPositiveSafeInteger(chunkSize)) {
		throw new RangeError('chunkSize must be a positive integer');
	}
	if (!isNonNegativeSafeInteger(totalBytes)) return 0;
	if (totalBytes === 0) return 0;
	return Math.ceil(totalBytes / chunkSize);
}

/** Deterministic byte range for a zero-based chunk index, or null when out of range. */
export function relayChunkRange(
	index: number,
	totalBytes: number,
	chunkSize: number = CHUNK_SIZE_BYTES
): RelayChunkRange | null {
	if (!isNonNegativeSafeInteger(index)) return null;
	if (!isPositiveSafeInteger(chunkSize)) return null;
	if (!isNonNegativeSafeInteger(totalBytes) || totalBytes === 0) return null;
	const count = Math.ceil(totalBytes / chunkSize);
	if (index >= count) return null;
	const offset = index * chunkSize;
	const endExclusive = Math.min(totalBytes, offset + chunkSize);
	const length = endExclusive - offset;
	if (length <= 0) return null;
	return {
		index,
		offset,
		endExclusive,
		endInclusive: endExclusive - 1,
		length
	};
}

/** Expired at or after `expiresAtSecs`; invalid timestamps are treated as expired. */
export function isRelayJobExpired(
	job: Pick<RelayJob, 'expiresAtSecs'>,
	nowSecs: number = Math.floor(Date.now() / 1000)
): boolean {
	if (!Number.isFinite(job.expiresAtSecs) || !Number.isFinite(nowSecs)) return true;
	return nowSecs >= job.expiresAtSecs;
}

/** Builds the metadata envelope for one upload chunk. */
export function relayChunkMeta(
	job: Pick<RelayJob, 'jobId' | 'relayDeviceId'>,
	sequence: number,
	offset: number
): RelayChunkMeta {
	return {
		jobId: job.jobId,
		relayDeviceId: job.relayDeviceId,
		sequence,
		offset
	};
}

/** Builds the upload payload for one fetched chunk without copying its bytes. */
export function relayFetchChunk(
	job: Pick<RelayJob, 'jobId' | 'relayDeviceId'>,
	sequence: number,
	offset: number,
	data: Uint8Array
): RelayFetchChunk {
	return {
		...relayChunkMeta(job, sequence, offset),
		data
	};
}

/** Lowercase upload headers derived from chunk metadata and the signed job token. */
export function relayChunkHeaders(
	chunk: RelayChunkMeta,
	token: string,
	totalBytes?: number
): ChunkHeaders {
	const headers: ChunkHeaders = {
		'x-relay-job-id': chunk.jobId,
		'x-relay-device-id': chunk.relayDeviceId,
		'x-relay-token': token,
		'x-relay-sequence': String(chunk.sequence),
		'x-relay-offset': String(chunk.offset)
	};
	if (totalBytes !== undefined && isPositiveSafeInteger(totalBytes)) {
		headers['x-relay-total-size'] = String(totalBytes);
	}
	return headers;
}

/**
 * Validates upload metadata against its signed job, deterministic chunk sequence,
 * chunk size and the job's byte-range/max-size bounds.
 */
export function validateUploadChunkMeta(
	meta: RelayUploadChunkMeta,
	job: Pick<RelayJob, 'jobId' | 'relayDeviceId' | 'rangeStart' | 'rangeEndInclusive' | 'maxBytes'>,
	totalBytes?: number,
	chunkSize: number = CHUNK_SIZE_BYTES
): boolean {
	if (!meta.jobId || !meta.relayDeviceId) return false;
	if (meta.jobId !== job.jobId || meta.relayDeviceId !== job.relayDeviceId) return false;
	if (!isPositiveSafeInteger(chunkSize)) return false;
	if (!isNonNegativeSafeInteger(meta.sequence)) return false;
	if (!isNonNegativeSafeInteger(meta.offset) || !isPositiveSafeInteger(meta.byteLength)) {
		return false;
	}
	if (meta.byteLength > chunkSize) return false;
	if (meta.offset !== meta.sequence * chunkSize) return false;
	if (!isNonNegativeSafeInteger(job.rangeStart)) return false;
	if (!isPositiveSafeInteger(job.maxBytes)) return false;

	let limit = job.maxBytes;
	if (job.rangeEndInclusive !== null) {
		if (
			!isNonNegativeSafeInteger(job.rangeEndInclusive) ||
			job.rangeEndInclusive < job.rangeStart
		) {
			return false;
		}
		const rangeLength = job.rangeEndInclusive - job.rangeStart + 1;
		if (!isPositiveSafeInteger(rangeLength)) return false;
		limit = Math.min(limit, rangeLength);
	}
	if (totalBytes !== undefined) {
		if (!isNonNegativeSafeInteger(totalBytes)) return false;
		limit = Math.min(limit, totalBytes);
	}
	const end = meta.offset + meta.byteLength;
	if (!Number.isSafeInteger(end) || end > limit) return false;
	if (end < limit && meta.byteLength !== chunkSize) return false;
	return true;
}

const RELAY_PROVIDER_DOMAINS: Record<ProviderKind, readonly string[]> = {
	youtube: ['googlevideo.com', 'youtube.com'],
	soundcloud: ['sndcdn.com', 'soundcloud.com']
};

/** Validates that a job URL is HTTPS on a reviewed provider media domain. */
export function isAllowedRelayJobUrl(url: string, provider: ProviderKind): boolean {
	if (typeof url !== 'string' || url.length === 0 || url.length > 4096) return false;
	try {
		const parsed = new URL(url);
		if (parsed.protocol !== 'https:') return false;
		if (parsed.username || parsed.password) return false;
		if (parsed.port && parsed.port !== '443') return false;
		const host = parsed.hostname.toLowerCase().replace(/\.$/, '');
		if (!host || host === 'localhost' || /^\d+(?:\.\d+){3}$/.test(host) || host.includes(':')) {
			return false;
		}
		return RELAY_PROVIDER_DOMAINS[provider].some(
			(domain) => host === domain || host.endsWith(`.${domain}`)
		);
	} catch {
		return false;
	}
}

function asRecord(value: unknown): Record<string, unknown> | null {
	return value && typeof value === 'object' && !Array.isArray(value)
		? (value as Record<string, unknown>)
		: null;
}

function requiredText(value: unknown, maxLength: number): string | null {
	if (typeof value !== 'string') return null;
	const trimmed = value.trim();
	return trimmed.length > 0 && trimmed.length <= maxLength ? trimmed : null;
}

function nonNegativeInteger(value: unknown): number | null {
	return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0 ? value : null;
}

function positiveInteger(value: unknown): number | null {
	const parsed = nonNegativeInteger(value);
	return parsed !== null && parsed > 0 ? parsed : null;
}

function optionalNonNegativeInteger(value: unknown): number | null | undefined {
	if (value === null || value === undefined) return null;
	return nonNegativeInteger(value) ?? undefined;
}

/** Parses `GET /api/relay/job` into a validated camelCase job, or null. */
export function parseRelayJobResponse(raw: unknown): RelayJob | null {
	const response = asRecord(raw);
	if (!response) return null;
	const job = asRecord(response.job);
	if (!job) return null;
	const jobId = requiredText(job.job_id, 128);
	const partyInstanceId = requiredText(job.party_instance_id, 128);
	const relayDeviceId = requiredText(job.relay_device_id, 128);
	const provider =
		job.provider === 'youtube' || job.provider === 'soundcloud' ? job.provider : null;
	const url = requiredText(job.url, 4096);
	const rangeStart = nonNegativeInteger(job.range_start);
	const rangeEndInclusive = optionalNonNegativeInteger(job.range_end_inclusive);
	const maxBytes = positiveInteger(job.max_bytes);
	const expiresAtSecs = nonNegativeInteger(job.expires_at_secs);
	const nonce = requiredText(job.nonce, 128);
	const sequence = nonNegativeInteger(job.sequence);
	const createdAtSecs = nonNegativeInteger(job.created_at_secs);
	const signature = requiredText(response.signature, 64);
	if (
		!jobId ||
		!partyInstanceId ||
		!relayDeviceId ||
		!provider ||
		!url ||
		rangeStart === null ||
		rangeEndInclusive === undefined ||
		maxBytes === null ||
		expiresAtSecs === null ||
		!nonce ||
		sequence === null ||
		createdAtSecs === null ||
		!signature ||
		signature.length !== 64 ||
		!/^[0-9a-f]+$/.test(signature) ||
		!isAllowedRelayJobUrl(url, provider)
	) {
		return null;
	}
	if (rangeEndInclusive !== null && rangeEndInclusive < rangeStart) return null;
	if (rangeEndInclusive !== null && rangeEndInclusive - rangeStart + 1 > maxBytes) return null;
	return {
		jobId,
		partyInstanceId,
		relayDeviceId,
		provider,
		url,
		rangeStart,
		rangeEndInclusive,
		maxBytes,
		expiresAtSecs,
		nonce,
		sequence,
		createdAtSecs,
		signature
	};
}

/** Parses one `POST /api/relay/upload` acknowledgement. */
export function parseRelayUploadAck(raw: unknown): RelayUploadAck | null {
	const record = asRecord(raw);
	if (!record) return null;
	const jobId = requiredText(record.job_id, 128);
	const sequence = nonNegativeInteger(record.sequence);
	const receivedBytes = nonNegativeInteger(record.received_bytes);
	if (
		!jobId ||
		sequence === null ||
		receivedBytes === null ||
		typeof record.complete !== 'boolean'
	) {
		return null;
	}
	return { jobId, sequence, receivedBytes, complete: record.complete };
}
