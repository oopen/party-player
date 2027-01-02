import {
	DEFAULT_MIN_THROUGHPUT_KBPS,
	detectEgress,
	hostEgressHash,
	type ConsentState,
	type EgressDetectionResult,
	type GuestRelayConfig,
	type GuestRelayLaneReport,
	type GuestRelayStatusRequest,
	type RelayFamily
} from '@party-player/shared';
import { reportRelayStatus } from './api';
import { GuestRelayExecutor } from './relay-executor';

export type GuestRelayNotice = 'detection_failed' | 'probe_pending' | 'probe_failed';

export interface GuestRelayLaneState {
	family: RelayFamily;
	detected: boolean;
	throughputKbps: number;
	rttMs: number;
	probeOk: boolean;
	consent: ConsentState;
	paused: boolean;
}

interface RelayEnvironment {
	hidden: boolean;
	metered: boolean;
	lowBattery: boolean;
}

interface RelayProbeMeasurement {
	throughputKbps: number;
	rttMs: number;
}

type RelayProbeOutcome = ({ ok: true } & RelayProbeMeasurement) | { ok: false };

interface NetworkInformationLike {
	saveData?: boolean;
	effectiveType?: string;
	type?: string;
	addEventListener?: (type: string, listener: EventListener) => void;
	removeEventListener?: (type: string, listener: EventListener) => void;
}

interface BatteryManagerLike {
	charging?: boolean;
	level?: number;
}

interface NavigatorWithRelayHints {
	connection?: NetworkInformationLike;
	getBattery?: () => Promise<BatteryManagerLike | null>;
}

const FAMILIES: readonly RelayFamily[] = ['ipv4', 'ipv6'];
const REFRESH_INTERVAL_MS = 60_000;
const PROBE_TIMEOUT_MS = 4_000;
const PROBE_MAX_BYTES = 64 * 1024;
const PROBE_RANGE_HEADER = 'bytes=0-65535';
const PROBE_MAX_THROUGHPUT_KBPS = 100_000;
const BATTERY_READ_TIMEOUT_MS = 1_000;
const LOW_BATTERY_THRESHOLD = 0.2;

function createLaneState(family: RelayFamily, paused = false): GuestRelayLaneState {
	return {
		family,
		detected: false,
		throughputKbps: 0,
		rttMs: 0,
		probeOk: false,
		consent: 'none',
		paused
	};
}

function cloneConfig(config: GuestRelayConfig): GuestRelayConfig {
	return {
		enabled: Boolean(config.enabled),
		party_instance_id: typeof config.party_instance_id === 'string' ? config.party_instance_id : '',
		salt_hex: typeof config.salt_hex === 'string' ? config.salt_hex : '',
		min_throughput_kbps:
			typeof config.min_throughput_kbps === 'number' &&
			Number.isFinite(config.min_throughput_kbps) &&
			config.min_throughput_kbps > 0
				? config.min_throughput_kbps
				: DEFAULT_MIN_THROUGHPUT_KBPS,
		detection_hosts: Array.isArray(config.detection_hosts) ? [...config.detection_hosts] : [],
		probe_urls: Array.isArray(config.probe_urls) ? [...config.probe_urls] : []
	};
}

function sameStringArray(
	a: readonly string[] | undefined,
	b: readonly string[] | undefined
): boolean {
	const left = a ?? [];
	const right = b ?? [];
	if (left.length !== right.length) return false;
	for (let index = 0; index < left.length; index += 1) {
		if (left[index] !== right[index]) return false;
	}
	return true;
}

function sameRelayConfig(a: GuestRelayConfig | null, b: GuestRelayConfig | null): boolean {
	if (a === b) return true;
	if (!a || !b) return false;
	return (
		a.enabled === b.enabled &&
		a.party_instance_id === b.party_instance_id &&
		a.salt_hex === b.salt_hex &&
		a.min_throughput_kbps === b.min_throughput_kbps &&
		sameStringArray(a.detection_hosts, b.detection_hosts) &&
		sameStringArray(a.probe_urls, b.probe_urls)
	);
}

function sanitizeFamilies(families: readonly RelayFamily[]): RelayFamily[] {
	const result: RelayFamily[] = [];
	for (const family of families) {
		if ((family === 'ipv4' || family === 'ipv6') && !result.includes(family)) result.push(family);
	}
	return result;
}

function getNavigator(): NavigatorWithRelayHints | null {
	return typeof navigator !== 'undefined'
		? (navigator as unknown as NavigatorWithRelayHints)
		: null;
}

function isDocumentHidden(): boolean {
	if (typeof document === 'undefined') return false;
	return document.visibilityState === 'hidden' || document.hidden === true;
}

function isConnectionMetered(): boolean {
	const connection = getNavigator()?.connection;
	if (!connection) return false;
	if (connection.saveData === true) return true;
	const effectiveType =
		typeof connection.effectiveType === 'string' ? connection.effectiveType : '';
	if (effectiveType === 'slow-2g' || effectiveType === '2g') return true;
	return connection.type === 'cellular';
}

function monotonicMs(): number {
	if (typeof performance !== 'undefined' && typeof performance.now === 'function') {
		return performance.now();
	}
	return Date.now();
}

async function readLowBattery(): Promise<boolean> {
	const nav = getNavigator();
	const getBattery = nav?.getBattery;
	if (!nav || typeof getBattery !== 'function') return false;
	return new Promise<boolean>((resolve) => {
		let settled = false;
		let timer: ReturnType<typeof setTimeout> | null = null;
		const finish = (value: boolean) => {
			if (settled) return;
			settled = true;
			if (timer !== null) clearTimeout(timer);
			resolve(value);
		};
		timer = setTimeout(() => finish(false), BATTERY_READ_TIMEOUT_MS);
		try {
			const pending = Promise.resolve(getBattery.call(nav));
			pending.then(
				(battery) => {
					if (!battery) {
						finish(false);
						return;
					}
					const level =
						typeof battery.level === 'number' && Number.isFinite(battery.level) ? battery.level : 1;
					const charging = battery.charging === true;
					finish(!charging && level <= LOW_BATTERY_THRESHOLD);
				},
				() => finish(false)
			);
		} catch {
			finish(false);
		}
	});
}

function computeEgressHash(saltHex: string, family: RelayFamily, rawIp: string): string | null {
	try {
		return hostEgressHash(saltHex, family, rawIp);
	} catch {
		return null;
	}
}

function isAllowedProbeUrl(url: string): boolean {
	if (!url) return false;
	try {
		const parsed = new URL(url);
		return parsed.protocol === 'https:' || parsed.protocol === 'http:';
	} catch {
		return false;
	}
}

function linkAbortSignals(parent: AbortSignal, child: AbortSignal): AbortSignal {
	if (parent.aborted) return parent;
	if (child.aborted) return child;
	const controller = new AbortController();
	const abort = () => controller.abort();
	parent.addEventListener('abort', abort, { once: true });
	child.addEventListener('abort', abort, { once: true });
	controller.signal.addEventListener(
		'abort',
		() => {
			parent.removeEventListener('abort', abort);
			child.removeEventListener('abort', abort);
		},
		{ once: true }
	);
	return controller.signal;
}

async function measureProbe(
	url: string,
	runSignal: AbortSignal
): Promise<RelayProbeMeasurement | null> {
	if (runSignal.aborted) return null;
	const controller = new AbortController();
	const onRunAbort = () => controller.abort();
	runSignal.addEventListener('abort', onRunAbort, { once: true });
	const timer = setTimeout(() => controller.abort(), PROBE_TIMEOUT_MS);
	const startedAt = monotonicMs();
	try {
		const response = await fetch(url, {
			method: 'GET',
			credentials: 'omit',
			cache: 'no-store',
			headers: { Range: PROBE_RANGE_HEADER },
			signal: controller.signal
		});
		const responseAt = monotonicMs();
		if (!response.ok) {
			try {
				await response.body?.cancel();
			} catch {
				// Ignore body cancellation errors.
			}
			return null;
		}
		const rttMs = Math.max(0, Math.round(responseAt - startedAt));
		let bytesRead = 0;
		if (response.body) {
			const reader = response.body.getReader();
			try {
				while (bytesRead < PROBE_MAX_BYTES) {
					const chunk = await reader.read();
					if (chunk.done) break;
					if (chunk.value && chunk.value.byteLength > 0) {
						bytesRead += Math.min(chunk.value.byteLength, PROBE_MAX_BYTES - bytesRead);
					}
				}
			} finally {
				try {
					await reader.cancel();
				} catch {
					// Ignore cancellation errors after the bounded read.
				}
			}
		} else {
			const buffer = await response.arrayBuffer();
			bytesRead = Math.min(buffer.byteLength, PROBE_MAX_BYTES);
		}
		if (bytesRead <= 0) return null;
		const finishedAt = monotonicMs();
		const transferMs = Math.max(1, finishedAt - responseAt);
		const throughputKbps = Math.round((bytesRead * 8) / transferMs);
		if (!Number.isFinite(throughputKbps) || throughputKbps <= 0) return null;
		return {
			throughputKbps: Math.min(PROBE_MAX_THROUGHPUT_KBPS, throughputKbps),
			rttMs
		};
	} catch {
		return null;
	} finally {
		clearTimeout(timer);
		runSignal.removeEventListener('abort', onRunAbort);
	}
}

export class GuestRelayController {
	config = $state<GuestRelayConfig | null>(null);
	detecting = $state(false);
	member = $state(false);
	paused = $state(false);
	lanes = $state<Record<RelayFamily, GuestRelayLaneState>>({
		ipv4: createLaneState('ipv4'),
		ipv6: createLaneState('ipv6')
	});
	promptFamilies = $state<RelayFamily[]>([]);
	notice = $state<GuestRelayNotice | null>(null);
	usageJobs = $state(0);
	usageBytes = $state(0);

	private executor: GuestRelayExecutor;
	private hashes: Record<RelayFamily, string | null> = { ipv4: null, ipv6: null };
	private suppressedPromptFamilies = new Set<RelayFamily>();
	private lastLowBattery = false;
	private started = false;
	private disposed = false;
	private listenersAttached = false;
	private connectionTarget: NetworkInformationLike | null = null;
	private refreshTimer: ReturnType<typeof setInterval> | null = null;
	private runAbort: AbortController | null = null;
	private runToken = 0;
	private generation = 0;
	private detectInFlight = false;
	private pendingRefresh = false;
	private reportRunning = false;
	private reportWanted = false;

	constructor() {
		this.executor = new GuestRelayExecutor({
			canExecute: () => this.canExecuteJobs(),
			onJobFinished: (bytes) => {
				this.usageJobs += 1;
				this.usageBytes += bytes;
			},
			onJobFailed: () => {}
		});
		this.start();
	}

	private canExecuteJobs(): boolean {
		if (!this.active || this.paused) return false;
		if (typeof navigator !== 'undefined' && navigator.onLine === false) return false;
		if (isDocumentHidden() || isConnectionMetered() || this.lastLowBattery) return false;
		const minKbps =
			this.config && this.config.min_throughput_kbps > 0
				? this.config.min_throughput_kbps
				: DEFAULT_MIN_THROUGHPUT_KBPS;
		return FAMILIES.some((family) => {
			const lane = this.lanes[family];
			return (
				lane.detected &&
				lane.consent === 'accepted' &&
				!lane.paused &&
				lane.probeOk &&
				lane.throughputKbps >= minKbps
			);
		});
	}

	private readonly handleOnline = (): void => {
		if (!this.started || this.disposed || !this.active) return;
		void this.refreshNow();
		this.executor.updateEligibility();
	};

	private readonly handleOffline = (): void => {
		if (!this.started || this.disposed) return;
		this.cancelActiveRun();
		this.executor.updateEligibility();
	};

	private readonly handleVisibility = (): void => {
		if (!this.started || this.disposed) return;
		if (isDocumentHidden()) {
			this.cancelActiveRun();
			this.prunePromptFamilies();
			void this.reportCurrentLanes();
			this.executor.updateEligibility();
		} else if (this.active) {
			void this.refreshNow();
			this.executor.updateEligibility();
		}
	};

	private readonly handleConnectionChange = (): void => {
		if (!this.started || this.disposed || !this.active) return;
		void this.refreshNow();
		this.executor.updateEligibility();
	};

	get enabled(): boolean {
		return Boolean(this.config?.enabled);
	}

	get active(): boolean {
		return Boolean(
			this.started &&
			!this.disposed &&
			this.member &&
			this.config?.enabled &&
			this.config.salt_hex.trim().length > 0
		);
	}

	get anyAccepted(): boolean {
		return this.lanes.ipv4.consent === 'accepted' || this.lanes.ipv6.consent === 'accepted';
	}

	get shouldShow(): boolean {
		if (!this.enabled || !this.member || this.disposed) return false;
		if (this.detecting || this.paused || this.promptFamilies.length > 0 || this.notice !== null) {
			return true;
		}
		if (this.anyAccepted) return true;
		for (const family of FAMILIES) {
			const lane = this.lanes[family];
			if (lane.detected || lane.consent !== 'none') return true;
		}
		return false;
	}

	start(): void {
		if (this.disposed || this.started) return;
		this.started = true;
		this.attachListeners();
		this.executor.start();
		if (this.active) {
			this.ensureTimer();
			void this.refreshNow();
		}
	}

	stop(): void {
		this.started = false;
		this.detachListeners();
		this.stopTimer();
		this.cancelActiveRun();
		this.executor.stop();
		this.resetRuntimeState();
	}

	dispose(): void {
		if (this.disposed) return;
		this.disposed = true;
		this.reportWanted = false;
		this.stop();
		this.executor.dispose();
		this.resetPartyState();
		this.config = null;
		this.member = false;
		this.generation += 1;
	}

	applyConfig(config: GuestRelayConfig | null): void {
		if (this.disposed) return;
		const next = config ? cloneConfig(config) : null;
		if (sameRelayConfig(this.config, next)) return;
		const previous = this.config;
		this.config = next;
		this.cancelActiveRun();
		this.executor.updateEligibility();

		if (!next) {
			this.stopTimer();
			this.resetPartyState();
			return;
		}

		if (!next.enabled) {
			this.stopTimer();
			this.resetRuntimeState();
			return;
		}

		const partyChanged = !previous || previous.party_instance_id !== next.party_instance_id;
		if (partyChanged) {
			this.resetPartyState();
		} else if (!previous.enabled || previous.salt_hex !== next.salt_hex) {
			this.resetRuntimeState();
		}

		if (next.salt_hex.trim().length === 0) {
			this.stopTimer();
			this.resetRuntimeState();
			this.notice = 'detection_failed';
			return;
		}

		if (this.member) {
			this.ensureTimer();
			void this.refreshNow();
		} else {
			this.stopTimer();
		}
		if (this.promptFamilies.length > 0) this.prunePromptFamilies();
		this.executor.updateEligibility();
	}

	setMember(member: boolean): void {
		if (this.disposed) return;
		const next = Boolean(member);
		if (this.member === next) return;
		this.member = next;
		this.cancelActiveRun();
		this.executor.updateEligibility();
		if (!next) {
			this.stopTimer();
			this.resetRuntimeState();
			return;
		}
		if (this.active) {
			this.ensureTimer();
			void this.refreshNow();
			this.executor.updateEligibility();
		}
	}

	async refreshNow(): Promise<void> {
		if (!this.active) return;
		if (this.detectInFlight) {
			this.pendingRefresh = true;
			return;
		}
		const config = this.config ? cloneConfig(this.config) : null;
		if (!config || !config.enabled || config.salt_hex.trim().length === 0) return;
		const generation = this.generation;
		const runToken = ++this.runToken;
		const abortController = new AbortController();
		this.runAbort = abortController;
		this.detectInFlight = true;
		this.pendingRefresh = false;
		this.detecting = true;
		const isStale = () =>
			this.disposed || this.generation !== generation || this.runToken !== runToken;

		try {
			const detectedFamilies = await this.detectAndApply(
				config.salt_hex,
				abortController.signal,
				isStale
			);
			if (isStale()) return;

			if (detectedFamilies.length === 0) {
				this.promptFamilies = [];
				this.notice = 'detection_failed';
				return;
			}

			if (config.probe_urls.length > 0) {
				const outcomes = await Promise.all(
					detectedFamilies.map(() => this.probeLane(config.probe_urls, abortController.signal))
				);
				if (isStale()) return;
				let anyProbeOk = false;
				detectedFamilies.forEach((family, index) => {
					const outcome = outcomes[index] ?? { ok: false };
					if (outcome.ok) {
						anyProbeOk = true;
						this.updateLane(family, {
							probeOk: true,
							throughputKbps: outcome.throughputKbps,
							rttMs: outcome.rttMs
						});
					} else {
						this.updateLane(family, { probeOk: false, throughputKbps: 0, rttMs: 0 });
					}
				});
				this.notice = anyProbeOk ? null : 'probe_failed';
			} else {
				for (const family of detectedFamilies) {
					this.updateLane(family, { probeOk: false, throughputKbps: 0, rttMs: 0 });
				}
				this.notice = 'probe_pending';
			}

			const environment = await this.deriveEnvironment();
			if (isStale()) return;
			this.prunePromptFamilies(environment);
			await this.reportCurrentLanes();
		} catch {
			if (!isStale()) {
				this.resetDetectionResults();
				this.promptFamilies = [];
				this.notice = 'detection_failed';
			}
		} finally {
			if (this.runToken === runToken) {
				this.detectInFlight = false;
				this.detecting = false;
				this.runAbort = null;
				abortController.abort();
				if (this.pendingRefresh && this.active && !this.disposed) {
					this.pendingRefresh = false;
					queueMicrotask(() => {
						if (!this.disposed) void this.refreshNow();
					});
				} else {
					this.pendingRefresh = false;
				}
			}
		}
	}

	accept(families: readonly RelayFamily[]): void {
		const selected = sanitizeFamilies(families);
		if (selected.length === 0) return;
		const currentlyPrompted = new Set(this.promptFamilies);
		for (const family of currentlyPrompted) {
			if (!selected.includes(family)) this.suppressedPromptFamilies.add(family);
		}
		for (const family of selected) {
			this.updateLane(family, { consent: 'accepted' });
		}
		this.promptFamilies = this.promptFamilies.filter((family) => !selected.includes(family));
		this.prunePromptFamilies();
		this.executor.updateEligibility();
		if (this.enabled && this.member) void this.reportCurrentLanes();
	}

	decline(): void {
		for (const family of FAMILIES) {
			if (this.lanes[family].consent !== 'accepted') {
				this.updateLane(family, { consent: 'declined' });
			}
			this.suppressedPromptFamilies.add(family);
		}
		this.promptFamilies = [];
		this.executor.updateEligibility();
		if (this.enabled && this.member) void this.reportCurrentLanes();
	}

	revoke(): void {
		for (const family of FAMILIES) {
			this.updateLane(family, { consent: 'revoked' });
			this.suppressedPromptFamilies.add(family);
		}
		this.paused = true;
		for (const family of FAMILIES) this.updateLane(family, { paused: true });
		this.promptFamilies = [];
		this.executor.updateEligibility();
		if (this.enabled && this.member) void this.reportCurrentLanes();
	}

	pause(): void {
		if (this.paused) return;
		this.paused = true;
		for (const family of FAMILIES) this.updateLane(family, { paused: true });
		this.promptFamilies = [];
		this.executor.updateEligibility();
		if (this.enabled && this.member) void this.reportCurrentLanes();
	}

	resume(): void {
		if (!this.paused) return;
		this.paused = false;
		for (const family of FAMILIES) this.updateLane(family, { paused: false });
		if (!this.enabled || !this.member) return;
		this.executor.updateEligibility();
		if (this.hashes.ipv4 || this.hashes.ipv6) {
			void this.reportCurrentLanes();
		} else {
			void this.refreshNow();
		}
	}

	// -------------------------------------------------------------------------
	// Detection / probe helpers
	// -------------------------------------------------------------------------

	private async detectAndApply(
		saltHex: string,
		runSignal: AbortSignal,
		isStale: () => boolean
	): Promise<RelayFamily[]> {
		let detection: EgressDetectionResult | null = null;
		try {
			detection = await detectEgress((url, init) => {
				if (isStale() || runSignal.aborted) {
					return Promise.reject(new Error('aborted'));
				}
				const signal = linkAbortSignals(runSignal, init.signal);
				return fetch(url, {
					signal,
					credentials: init.credentials,
					cache: init.cache
				});
			});
		} catch {
			if (!isStale()) this.resetDetectionResults();
			return [];
		}
		if (isStale() || !detection) return [];

		const detectedFamilies: RelayFamily[] = [];
		for (const family of FAMILIES) {
			const result = detection[family];
			const hash = result.detected ? computeEgressHash(saltHex, family, result.rawIp) : null;
			this.hashes[family] = hash;
			if (hash) {
				detectedFamilies.push(family);
				this.updateLane(family, {
					detected: true,
					probeOk: false,
					throughputKbps: 0,
					rttMs: 0,
					paused: this.paused
				});
			} else {
				this.updateLane(family, {
					detected: false,
					probeOk: false,
					throughputKbps: 0,
					rttMs: 0,
					paused: this.paused
				});
			}
		}
		return detectedFamilies;
	}

	private async probeLane(
		urls: readonly string[],
		runSignal: AbortSignal
	): Promise<RelayProbeOutcome> {
		for (const rawUrl of urls) {
			if (runSignal.aborted) break;
			const url = rawUrl.trim();
			if (!isAllowedProbeUrl(url)) continue;
			const measurement = await measureProbe(url, runSignal);
			if (measurement) return { ok: true, ...measurement };
		}
		return { ok: false };
	}

	private async deriveEnvironment(): Promise<RelayEnvironment> {
		const lowBattery = await readLowBattery();
		this.lastLowBattery = lowBattery;
		return {
			hidden: isDocumentHidden(),
			metered: isConnectionMetered(),
			lowBattery
		};
	}

	private readEnvironmentSync(): RelayEnvironment {
		return {
			hidden: isDocumentHidden(),
			metered: isConnectionMetered(),
			lowBattery: this.lastLowBattery
		};
	}

	// -------------------------------------------------------------------------
	// Reporting / consent prompt
	// -------------------------------------------------------------------------

	private buildStatusRequest(environment: RelayEnvironment): GuestRelayStatusRequest | null {
		if (!this.config?.enabled || !this.member) return null;
		const lanes: GuestRelayLaneReport[] = [];
		for (const family of FAMILIES) {
			const hash = this.hashes[family];
			const lane = this.lanes[family];
			if (!hash || !lane.detected) continue;
			const throughputKbps =
				Number.isFinite(lane.throughputKbps) && lane.throughputKbps > 0
					? Math.round(lane.throughputKbps)
					: 0;
			const rttMs = Number.isFinite(lane.rttMs) && lane.rttMs > 0 ? Math.round(lane.rttMs) : 0;
			lanes.push({
				family,
				egress_hash: hash,
				throughput_kbps: throughputKbps,
				rtt_ms: rttMs,
				probe_ok: lane.probeOk,
				consent: lane.consent,
				paused: this.paused || lane.paused,
				hidden: environment.hidden,
				metered: environment.metered,
				low_battery: environment.lowBattery
			});
		}
		if (lanes.length === 0) return null;
		return { lanes };
	}

	private async reportCurrentLanes(): Promise<void> {
		if (this.disposed) return;
		this.reportWanted = true;
		if (this.reportRunning) return;
		this.reportRunning = true;
		try {
			while (this.reportWanted && !this.disposed) {
				this.reportWanted = false;
				if (!this.config?.enabled || !this.member) return;
				const environment = await this.deriveEnvironment();
				if (this.disposed) return;
				if (!this.config?.enabled || !this.member) return;
				const generation = this.generation;
				const request = this.buildStatusRequest(environment);
				if (!request) continue;
				const response = await reportRelayStatus(request);
				if (this.disposed || generation !== this.generation) continue;
				if (response) {
					this.applyPromptResponse(response.prompt_families, environment);
				}
			}
		} finally {
			this.reportRunning = false;
		}
	}

	private isLocallyPromptEligible(family: RelayFamily, environment: RelayEnvironment): boolean {
		const config = this.config;
		if (!config?.enabled) return false;
		const lane = this.lanes[family];
		const hash = this.hashes[family];
		if (!hash || !lane.detected) return false;
		if (lane.consent !== 'none') return false;
		if (this.paused || environment.hidden || environment.metered || environment.lowBattery) {
			return false;
		}
		if (this.suppressedPromptFamilies.has(family)) return false;
		if (!lane.probeOk) return false;
		const minKbps =
			config.min_throughput_kbps > 0 ? config.min_throughput_kbps : DEFAULT_MIN_THROUGHPUT_KBPS;
		return Number.isFinite(lane.throughputKbps) && lane.throughputKbps >= minKbps;
	}

	private applyPromptResponse(
		offered: readonly RelayFamily[],
		environment: RelayEnvironment
	): void {
		this.promptFamilies = sanitizeFamilies(offered).filter((family) =>
			this.isLocallyPromptEligible(family, environment)
		);
	}

	private prunePromptFamilies(environment: RelayEnvironment = this.readEnvironmentSync()): void {
		if (this.promptFamilies.length === 0) return;
		this.promptFamilies = this.promptFamilies.filter((family) =>
			this.isLocallyPromptEligible(family, environment)
		);
	}

	// -------------------------------------------------------------------------
	// State helpers / lifecycle
	// -------------------------------------------------------------------------

	private updateLane(family: RelayFamily, patch: Partial<GuestRelayLaneState>): void {
		const next = { ...this.lanes };
		next[family] = { ...this.lanes[family], ...patch, family };
		this.lanes = next;
	}

	private resetDetectionResults(): void {
		this.hashes = { ipv4: null, ipv6: null };
		for (const family of FAMILIES) {
			this.updateLane(family, {
				detected: false,
				probeOk: false,
				throughputKbps: 0,
				rttMs: 0,
				paused: this.paused
			});
		}
	}

	private resetRuntimeState(): void {
		this.resetDetectionResults();
		this.promptFamilies = [];
		this.notice = null;
		this.detecting = false;
	}

	private resetPartyState(): void {
		this.paused = false;
		this.usageJobs = 0;
		this.usageBytes = 0;
		this.suppressedPromptFamilies.clear();
		this.lastLowBattery = false;
		this.hashes = { ipv4: null, ipv6: null };
		this.lanes = {
			ipv4: createLaneState('ipv4'),
			ipv6: createLaneState('ipv6')
		};
		this.promptFamilies = [];
		this.notice = null;
		this.detecting = false;
	}

	private cancelActiveRun(): void {
		this.generation += 1;
		this.runToken += 1;
		this.runAbort?.abort();
		this.runAbort = null;
		this.detectInFlight = false;
		this.pendingRefresh = false;
		this.detecting = false;
	}

	private ensureTimer(): void {
		if (this.refreshTimer || !this.started || this.disposed || !this.active) return;
		this.refreshTimer = setInterval(() => {
			if (!this.started || this.disposed || !this.active) return;
			if (isDocumentHidden()) return;
			void this.refreshNow();
		}, REFRESH_INTERVAL_MS);
	}

	private stopTimer(): void {
		if (this.refreshTimer) {
			clearInterval(this.refreshTimer);
			this.refreshTimer = null;
		}
	}

	private attachListeners(): void {
		if (this.listenersAttached) return;
		let attached = false;
		if (typeof window !== 'undefined') {
			window.addEventListener('online', this.handleOnline);
			window.addEventListener('offline', this.handleOffline);
			attached = true;
		}
		if (typeof document !== 'undefined') {
			document.addEventListener('visibilitychange', this.handleVisibility);
			attached = true;
		}
		const connection = getNavigator()?.connection;
		if (connection && typeof connection.addEventListener === 'function') {
			connection.addEventListener('change', this.handleConnectionChange);
			this.connectionTarget = connection;
			attached = true;
		}
		this.listenersAttached = attached;
	}

	private detachListeners(): void {
		if (!this.listenersAttached) return;
		if (typeof window !== 'undefined') {
			window.removeEventListener('online', this.handleOnline);
			window.removeEventListener('offline', this.handleOffline);
		}
		if (typeof document !== 'undefined') {
			document.removeEventListener('visibilitychange', this.handleVisibility);
		}
		const connection = this.connectionTarget ?? getNavigator()?.connection;
		if (connection && typeof connection.removeEventListener === 'function') {
			connection.removeEventListener('change', this.handleConnectionChange);
		}
		this.connectionTarget = null;
		this.listenersAttached = false;
	}
}
