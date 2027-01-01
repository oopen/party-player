import type { RelayFamily } from './hash';

export type ConsentState = 'none' | 'prompted' | 'accepted' | 'declined' | 'revoked';
export type ProviderKind = 'youtube' | 'soundcloud';

export const PROVIDER_KINDS: readonly ProviderKind[] = ['youtube', 'soundcloud'];

export interface ProviderCapability {
	provider: ProviderKind;
	browserEligible: boolean;
	helperEligible: boolean;
	rangeSupported: boolean;
	corsReadable: boolean;
	ipv4Reachable: boolean;
	ipv6Reachable: boolean;
	probeOk: boolean;
	throughputKbps: number;
	rttMs: number;
}

export type ProviderCapabilities = Record<ProviderKind, ProviderCapability>;

export function defaultProviderCapability(provider: ProviderKind): ProviderCapability {
	return {
		provider,
		browserEligible: false,
		helperEligible: false,
		rangeSupported: false,
		corsReadable: false,
		ipv4Reachable: false,
		ipv6Reachable: false,
		probeOk: false,
		throughputKbps: 0,
		rttMs: 0
	};
}

export function defaultProviderCapabilities(): ProviderCapabilities {
	return {
		youtube: defaultProviderCapability('youtube'),
		soundcloud: defaultProviderCapability('soundcloud')
	};
}

export const DEFAULT_PROVIDER_CAPABILITIES: ProviderCapabilities = defaultProviderCapabilities();

export interface LaneState {
	family: RelayFamily;
	egressHash: string | null;
	masterHash: string | null;
	consent: ConsentState;
	throughputKbps: number;
	rttMs: number;
	probeOk: boolean;
	paused: boolean;
	hidden: boolean;
	metered: boolean;
	lowBattery: boolean;
	capabilities: ProviderCapabilities;
	activeJobs: number;
	bytesRelayed: number;
	failures: number;
	successRate: number;
	ewmaThroughputKbps: number;
	ewmaRttMs: number;
	lastHeartbeatSecs: number;
}

export interface LaneObservation {
	egressHash?: string | null;
	masterHash?: string | null;
	throughputKbps?: number;
	rttMs?: number;
	probeOk?: boolean;
	hidden?: boolean;
	metered?: boolean;
	lowBattery?: boolean;
	capabilities?: Partial<ProviderCapabilities>;
	activeJobs?: number;
	bytesRelayed?: number;
	failures?: number;
	successRate?: number;
	ewmaThroughputKbps?: number;
	ewmaRttMs?: number;
	lastHeartbeatSecs?: number;
}

export const DEFAULT_MIN_THROUGHPUT_KBPS = 500;

function cloneCapabilities(capabilities: ProviderCapabilities): ProviderCapabilities {
	return {
		youtube: { ...capabilities.youtube },
		soundcloud: { ...capabilities.soundcloud }
	};
}

/** True only when both hashes are known and differ from each other. */
export function laneHashDiffers(lane: Pick<LaneState, 'egressHash' | 'masterHash'>): boolean {
	const { egressHash, masterHash } = lane;
	return (
		typeof egressHash === 'string' &&
		egressHash.length > 0 &&
		typeof masterHash === 'string' &&
		masterHash.length > 0 &&
		egressHash !== masterHash
	);
}

/** Base lane eligibility independent of consent state. */
export function laneBaseEligible(
	lane: LaneState,
	minKbps: number = DEFAULT_MIN_THROUGHPUT_KBPS
): boolean {
	return (
		laneHashDiffers(lane) &&
		lane.probeOk &&
		Number.isFinite(lane.throughputKbps) &&
		lane.throughputKbps >= minKbps &&
		!lane.paused &&
		!lane.hidden &&
		!lane.metered &&
		!lane.lowBattery
	);
}

/** A lane may prompt only once, while consent is still `none`, and only if eligible. */
export function lanePromptEligible(
	lane: LaneState,
	minKbps: number = DEFAULT_MIN_THROUGHPUT_KBPS
): boolean {
	return lane.consent === 'none' && laneBaseEligible(lane, minKbps);
}

/** A lane is actively usable only while consent is accepted and it remains eligible. */
export function laneActiveEligible(
	lane: LaneState,
	minKbps: number = DEFAULT_MIN_THROUGHPUT_KBPS
): boolean {
	return lane.consent === 'accepted' && laneBaseEligible(lane, minKbps);
}

/**
 * Applies a detection/probe/usage observation immutably. Consent is never changed,
 * so an IP/hash change cannot reset accepted consent or re-enable prompting.
 */
export function applyLaneObservation(lane: LaneState, observation: LaneObservation): LaneState {
	const next: LaneState = {
		...lane,
		capabilities: cloneCapabilities(lane.capabilities)
	};

	if (observation.egressHash !== undefined) next.egressHash = observation.egressHash;
	if (observation.masterHash !== undefined) next.masterHash = observation.masterHash;
	if (observation.throughputKbps !== undefined) next.throughputKbps = observation.throughputKbps;
	if (observation.rttMs !== undefined) next.rttMs = observation.rttMs;
	if (observation.probeOk !== undefined) next.probeOk = observation.probeOk;
	if (observation.hidden !== undefined) next.hidden = observation.hidden;
	if (observation.metered !== undefined) next.metered = observation.metered;
	if (observation.lowBattery !== undefined) next.lowBattery = observation.lowBattery;
	if (observation.activeJobs !== undefined) next.activeJobs = observation.activeJobs;
	if (observation.bytesRelayed !== undefined) next.bytesRelayed = observation.bytesRelayed;
	if (observation.failures !== undefined) next.failures = observation.failures;
	if (observation.successRate !== undefined) next.successRate = observation.successRate;
	if (observation.ewmaThroughputKbps !== undefined) {
		next.ewmaThroughputKbps = observation.ewmaThroughputKbps;
	}
	if (observation.ewmaRttMs !== undefined) next.ewmaRttMs = observation.ewmaRttMs;
	if (observation.lastHeartbeatSecs !== undefined) {
		next.lastHeartbeatSecs = observation.lastHeartbeatSecs;
	}

	if (observation.capabilities) {
		for (const provider of PROVIDER_KINDS) {
			const capability = observation.capabilities[provider];
			if (capability) next.capabilities[provider] = { ...capability };
		}
	}

	return next;
}

/** Grants explicit consent only for a lane matching the requested family. */
export function acceptConsent(lane: LaneState, family: RelayFamily): LaneState {
	const next: LaneState = { ...lane, capabilities: cloneCapabilities(lane.capabilities) };
	if (lane.family === family) next.consent = 'accepted';
	return next;
}

export function declineConsent(lane: LaneState): LaneState {
	return {
		...lane,
		consent: 'declined',
		activeJobs: 0,
		capabilities: cloneCapabilities(lane.capabilities)
	};
}

export function revokeConsent(lane: LaneState): LaneState {
	return {
		...lane,
		consent: 'revoked',
		activeJobs: 0,
		capabilities: cloneCapabilities(lane.capabilities)
	};
}

export function pauseLane(lane: LaneState): LaneState {
	return {
		...lane,
		paused: true,
		activeJobs: 0,
		capabilities: cloneCapabilities(lane.capabilities)
	};
}

export function resumeLane(lane: LaneState): LaneState {
	return {
		...lane,
		paused: false,
		capabilities: cloneCapabilities(lane.capabilities)
	};
}

/** Formats a measured throughput as kbit/s or Mbit/s for display. */
export function formatThroughput(kbps: number | null | undefined, fallback = '—'): string {
	if (typeof kbps !== 'number' || !Number.isFinite(kbps) || kbps < 0) return fallback;
	if (kbps >= 1000) return `${(kbps / 1000).toFixed(1)} Mbit/s`;
	return `${Math.round(kbps)} kbit/s`;
}
