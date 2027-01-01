import type { ConsentState } from './eligibility';
import type { RelayFamily } from './hash';
import { RELAY_DETECTION_HOSTS } from './detection';

/** Non-secret relay configuration delivered to guests through the authenticated sync view. */
export interface GuestRelayConfig {
	enabled: boolean;
	party_instance_id: string;
	salt_hex: string;
	min_throughput_kbps: number;
	detection_hosts: string[];
	/** Optional reviewed provider probe URLs; empty until the Phase 0 go/no-go approves providers. */
	probe_urls: string[];
}

export const DISABLED_GUEST_RELAY_CONFIG: GuestRelayConfig = {
	enabled: false,
	party_instance_id: '',
	salt_hex: '',
	min_throughput_kbps: 500,
	detection_hosts: [...RELAY_DETECTION_HOSTS],
	probe_urls: []
};

/** One family lane reported by a guest/screen to the Master (hashes only, never raw IPs). */
export interface GuestRelayLaneReport {
	family: RelayFamily;
	egress_hash: string;
	throughput_kbps: number;
	rtt_ms: number;
	probe_ok: boolean;
	consent: ConsentState;
	paused: boolean;
	hidden: boolean;
	metered: boolean;
	low_battery: boolean;
}

export interface GuestRelayStatusRequest {
	lanes: GuestRelayLaneReport[];
}

export interface GuestRelayStatusResponse {
	prompt_families: RelayFamily[];
}
