import {
	CHUNK_SIZE_BYTES,
	isAllowedRelayJobUrl,
	isRelayJobExpired,
	validateUploadChunkMeta,
	type RelayJob
} from '@party-player/shared';
import { fetchNextRelayJob, uploadRelayChunk } from './api';

export interface GuestRelayExecutorHooks {
	/** Whether the guest may currently poll for and execute relay jobs. */
	canExecute: () => boolean;
	/** Called after a job has been fully uploaded. */
	onJobFinished?: (bytes: number) => void;
	/** Called when a non-aborted job attempt fails. */
	onJobFailed?: () => void;
}

const POLL_INTERVAL_MS = 3_000;

/**
 * Browser Audio Fetch Relay executor.
 *
 * Polls the authenticated same-origin job endpoint while a consented, eligible lane is active,
 * fetches only signed allowlisted provider URLs with `credentials: 'omit'` and Range, streams
 * bounded chunks, and uploads them to `/api/relay/upload`. Any pause/revoke/hidden/offline or
 * config/member change aborts the active fetch and upload immediately.
 */
export class GuestRelayExecutor {
	private pollTimer: ReturnType<typeof setInterval> | null = null;
	private pollAbort: AbortController | null = null;
	private jobAbort: AbortController | null = null;
	private activeJobId: string | null = null;
	private polling = false;
	private started = false;
	private disposed = false;

	constructor(private readonly hooks: GuestRelayExecutorHooks) {}

	start(): void {
		if (this.disposed) return;
		this.started = true;
		this.updateEligibility();
	}

	stop(): void {
		this.started = false;
		this.clearTimer();
		this.abortWork();
	}

	dispose(): void {
		if (this.disposed) return;
		this.disposed = true;
		this.stop();
	}

	/** Re-evaluates whether polling/execution is allowed and aborts work when it is not. */
	updateEligibility(): void {
		if (this.disposed || !this.started || !this.hooks.canExecute()) {
			this.clearTimer();
			this.abortWork();
			return;
		}
		this.ensureTimer();
		void this.pollOnce();
	}

	private ensureTimer(): void {
		if (this.pollTimer) return;
		this.pollTimer = setInterval(() => {
			void this.pollOnce();
		}, POLL_INTERVAL_MS);
	}

	private clearTimer(): void {
		if (this.pollTimer) {
			clearInterval(this.pollTimer);
			this.pollTimer = null;
		}
	}

	private abortWork(): void {
		this.pollAbort?.abort();
		this.pollAbort = null;
		this.jobAbort?.abort();
		this.jobAbort = null;
		this.activeJobId = null;
	}

	private async pollOnce(): Promise<void> {
		if (
			this.disposed ||
			!this.started ||
			this.polling ||
			this.activeJobId !== null ||
			!this.hooks.canExecute()
		) {
			return;
		}
		this.polling = true;
		const controller = new AbortController();
		this.pollAbort = controller;
		try {
			const job = await fetchNextRelayJob(controller.signal);
			if (
				!job ||
				this.disposed ||
				controller.signal.aborted ||
				!this.hooks.canExecute() ||
				isRelayJobExpired(job) ||
				!isAllowedRelayJobUrl(job.url, job.provider)
			) {
				return;
			}
			await this.executeJob(job);
		} finally {
			this.polling = false;
			if (this.pollAbort === controller) this.pollAbort = null;
		}
	}

	private async executeJob(job: RelayJob): Promise<void> {
		const controller = new AbortController();
		this.jobAbort = controller;
		this.activeJobId = job.jobId;
		let uploaded = 0;
		let success = false;
		let reader: ReadableStreamDefaultReader<Uint8Array> | null = null;
		try {
			const rangeHeader =
				job.rangeEndInclusive !== null
					? `bytes=${job.rangeStart}-${job.rangeEndInclusive}`
					: undefined;
			const headers: Record<string, string> = {};
			if (rangeHeader) headers.Range = rangeHeader;
			const response = await fetch(job.url, {
				method: 'GET',
				credentials: 'omit',
				cache: 'no-store',
				redirect: 'follow',
				headers,
				signal: controller.signal
			});
			if (
				!isAllowedRelayJobUrl(response.url || job.url, job.provider) ||
				(response.status !== 200 && response.status !== 206) ||
				!response.body
			) {
				throw new Error('relay fetch failed');
			}
			const rangeLength =
				job.rangeEndInclusive !== null ? job.rangeEndInclusive - job.rangeStart + 1 : null;
			let expectedTotal = rangeLength;
			if (expectedTotal === null) {
				const rawLength = response.headers.get('content-length');
				const parsed = rawLength ? Number(rawLength) : Number.NaN;
				if (Number.isSafeInteger(parsed) && parsed > 0) expectedTotal = parsed;
			}
			if (
				expectedTotal === null ||
				!Number.isSafeInteger(expectedTotal) ||
				expectedTotal <= 0 ||
				expectedTotal > job.maxBytes
			) {
				throw new Error('relay size invalid');
			}
			reader = response.body.getReader();
			const buffer = new Uint8Array(CHUNK_SIZE_BYTES);
			let buffered = 0;
			let totalSeen = 0;
			let sequence = 0;
			const flushChunk = async (): Promise<void> => {
				if (buffered === 0) return;
				const chunk = buffer.slice(0, buffered);
				const offset = sequence * CHUNK_SIZE_BYTES;
				const meta = {
					jobId: job.jobId,
					relayDeviceId: job.relayDeviceId,
					sequence,
					offset,
					byteLength: chunk.byteLength
				};
				if (!validateUploadChunkMeta(meta, job, expectedTotal, CHUNK_SIZE_BYTES)) {
					throw new Error('relay chunk metadata invalid');
				}
				const ack = await uploadRelayChunk(
					job,
					sequence,
					offset,
					chunk,
					expectedTotal,
					controller.signal
				);
				if (
					!ack ||
					ack.jobId !== job.jobId ||
					ack.sequence !== sequence ||
					ack.receivedBytes < uploaded + chunk.byteLength
				) {
					throw new Error('relay upload failed');
				}
				uploaded += chunk.byteLength;
				sequence += 1;
				buffered = 0;
			};
			for (;;) {
				const { done, value } = await reader.read();
				if (done) break;
				if (!value || value.byteLength === 0) continue;
				let view = value;
				while (view.byteLength > 0) {
					const space = CHUNK_SIZE_BYTES - buffered;
					const take = Math.min(space, view.byteLength);
					buffer.set(view.subarray(0, take), buffered);
					buffered += take;
					totalSeen += take;
					view = view.subarray(take);
					if (totalSeen > expectedTotal || totalSeen > job.maxBytes) {
						throw new Error('relay payload exceeded bounds');
					}
					if (buffered === CHUNK_SIZE_BYTES) await flushChunk();
				}
			}
			if (totalSeen !== expectedTotal) throw new Error('relay payload truncated');
			await flushChunk();
			if (uploaded !== expectedTotal) throw new Error('relay upload incomplete');
			success = true;
		} catch {
			if (reader) {
				try {
					await reader.cancel();
				} catch {
					// Ignore cancellation errors.
				}
			}
		} finally {
			if (this.jobAbort === controller) this.jobAbort = null;
			if (this.activeJobId === job.jobId) this.activeJobId = null;
			if (success) {
				this.hooks.onJobFinished?.(uploaded);
			} else if (!controller.signal.aborted) {
				this.hooks.onJobFailed?.();
			}
		}
	}
}
