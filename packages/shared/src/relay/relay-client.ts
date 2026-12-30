import type { ProviderKind } from './eligibility';

export interface RelayJob {
	jobId: string;
	partyInstanceId: string;
	relayDeviceId: string;
	provider: ProviderKind;
	url: string;
	rangeStart: number;
	rangeEndInclusive: number;
	maxBytes: number;
	expiresAtSecs: number;
	nonce: string;
	signature: string;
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
	'x-relay-sequence': string;
	'x-relay-offset': string;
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

/** Lowercase upload headers derived from chunk metadata. */
export function relayChunkHeaders(chunk: RelayChunkMeta): ChunkHeaders {
	return {
		'x-relay-job-id': chunk.jobId,
		'x-relay-device-id': chunk.relayDeviceId,
		'x-relay-sequence': String(chunk.sequence),
		'x-relay-offset': String(chunk.offset)
	};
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
	if (job.rangeEndInclusive < job.rangeStart) return false;
	if (!isPositiveSafeInteger(job.maxBytes)) return false;

	const rangeLength = job.rangeEndInclusive - job.rangeStart + 1;
	if (!isPositiveSafeInteger(rangeLength)) return false;
	let limit = Math.min(job.maxBytes, rangeLength);
	if (totalBytes !== undefined) {
		if (!isNonNegativeSafeInteger(totalBytes)) return false;
		limit = Math.min(limit, totalBytes);
	}
	const end = meta.offset + meta.byteLength;
	if (!Number.isSafeInteger(end) || end > limit) return false;
	if (end < limit && meta.byteLength !== chunkSize) return false;
	return true;
}
