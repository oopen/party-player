import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';

// ---------------------------------------------------------------------------
// Contract types (nested fields snake_case, mirrored from the Tauri backend)
// ---------------------------------------------------------------------------

export type JoinPolicy = 'open' | 'approval_required' | 'closed';
export type VoteOutcome = 'open' | 'passed' | 'rejected' | 'expired';

export interface PendingJoinView {
	participant: string;
	display_name: string;
	sequence: number;
}

export interface MemberView {
	participant: string;
	display_name: string;
	pending_count: number;
}

export interface PendingProposalView {
	participant: string;
	display_name: string;
	proposal_id: string;
	title: string;
	submitted_seq: number;
}

export interface RoundView {
	number: number;
	eligible_order: string[];
}

export interface PlaybackView {
	playback_id: string;
	round: number;
	participant: string;
	display_name: string | null;
	title: string;
	provider: string;
	source_id: string;
}

export interface SkipView {
	playback_id: string;
	outcome: VoteOutcome;
	eligible_voters: number;
	yes_votes: number;
	no_votes: number;
	votes_cast: number;
	open: boolean;
}

export interface AuditEntry {
	sequence: number;
	event: { type: string; [key: string]: unknown };
}

export interface PartySnapshot {
	party_name: string;
	join_policy: JoinPolicy;
	pending_joins: PendingJoinView[];
	members: MemberView[];
	pending_proposals: PendingProposalView[];
	current_round: RoundView | null;
	current_playback: PlaybackView | null;
	skip: SkipView | null;
	audit: AuditEntry[];
}

export interface PlaybackStatus {
	playing: boolean;
	paused: boolean;
	path: string | null;
	position_secs: number | null;
	/** Output volume, normalized `0.0..=1.0`. */
	volume: number;
	/** True while the current track is being resolved/downloaded before playback starts. */
	preparing?: boolean;
	/** Download progress fraction `0.0..=1.0` when known (HLS segments). */
	prepare_progress?: number | null;
	/** Bytes downloaded so far while preparing. */
	prepare_bytes?: number;
}

export interface GuestServerInfo {
	base_url: string;
	local_url: string;
	invite_url: string;
	qr_svg: string;
	port: number;
	mdns_service_name: string | null;
	mdns_host: string | null;
	mdns_error: string | null;
}

export interface TunnelStatus {
	active: boolean;
	public_url: string | null;
	provider: string;
	error: string | null;
}

export interface RuntimeStatus {
	active: boolean;
	guest_running: boolean;
	info: GuestServerInfo | null;
	tunnel: TunnelStatus;
	error: string | null;
}

export interface AppInfo {
	name: string;
	version: string;
	target: string;
}

export interface PartyNotice {
	level: 'info' | 'error';
	message: string;
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

export const getSnapshot = () => invoke<PartySnapshot>('get_snapshot');
export const getPlaybackStatus = () => invoke<PlaybackStatus>('get_playback_status');
export const getRuntimeStatus = () => invoke<RuntimeStatus>('get_runtime_status');
export const startParty = () => invoke<RuntimeStatus>('start_party');
export const stopParty = () => invoke<RuntimeStatus>('stop_party');
export const pausePlayback = () => invoke<PlaybackStatus>('pause_playback');
export const resumePlayback = () => invoke<PlaybackStatus>('resume_playback');
export const skipCurrent = () => invoke<PartySnapshot>('skip_current');
export const setPlaybackVolume = (volume: number) =>
	invoke<PlaybackStatus>('set_playback_volume', { volume });
export const setJoinPolicy = (policy: JoinPolicy) =>
	invoke<PartySnapshot>('set_join_policy', { policy });
export const kickParticipant = (participant: string) =>
	invoke<PartySnapshot>('kick_participant', { participant });
export const approveJoin = (participant: string) =>
	invoke<PartySnapshot>('approve_join', { participant });
export const rejectJoin = (participant: string) =>
	invoke<PartySnapshot>('reject_join', { participant });
export const openKioskWindow = () => invoke<void>('open_kiosk_window');
export const getAppInfo = () => invoke<AppInfo>('get_app_info');

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

export const PARTY_EVENT = {
	state: 'party://state',
	playback: 'party://playback',
	runtime: 'party://runtime',
	notice: 'party://notice'
} as const;

export function onPartyState(handler: (snapshot: PartySnapshot) => void): Promise<UnlistenFn> {
	return listen<PartySnapshot>(PARTY_EVENT.state, (event) => handler(event.payload));
}

export function onPartyPlayback(handler: (status: PlaybackStatus) => void): Promise<UnlistenFn> {
	return listen<PlaybackStatus>(PARTY_EVENT.playback, (event) => handler(event.payload));
}

export function onPartyRuntime(handler: (runtime: RuntimeStatus) => void): Promise<UnlistenFn> {
	return listen<RuntimeStatus>(PARTY_EVENT.runtime, (event) => handler(event.payload));
}

export function onPartyNotice(handler: (notice: PartyNotice) => void): Promise<UnlistenFn> {
	return listen<PartyNotice>(PARTY_EVENT.notice, (event) => handler(event.payload));
}

export interface PartyEventHandlers {
	onState?: (snapshot: PartySnapshot) => void;
	onPlayback?: (status: PlaybackStatus) => void;
	onRuntime?: (runtime: RuntimeStatus) => void;
	onNotice?: (notice: PartyNotice) => void;
}

/**
 * Subscribes to every requested `party://` event and resolves with a cleanup
 * function that unlistens all of them. Rejects if any subscription fails.
 */
export async function subscribePartyEvents(handlers: PartyEventHandlers): Promise<() => void> {
	const unlisteners = await Promise.all([
		handlers.onState ? onPartyState(handlers.onState) : Promise.resolve(null),
		handlers.onPlayback ? onPartyPlayback(handlers.onPlayback) : Promise.resolve(null),
		handlers.onRuntime ? onPartyRuntime(handlers.onRuntime) : Promise.resolve(null),
		handlers.onNotice ? onPartyNotice(handlers.onNotice) : Promise.resolve(null)
	]);
	const active = unlisteners.filter((unlisten): unlisten is UnlistenFn => unlisten !== null);
	return () => {
		for (const unlisten of active) {
			try {
				unlisten();
			} catch {
				// Listener already released.
			}
		}
	};
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/** Formats seconds as `m:ss` or `h:mm:ss`; returns an em dash when unknown. */
export function formatDuration(seconds: number | null | undefined): string {
	if (seconds == null || !Number.isFinite(seconds)) return '—';
	const total = Math.max(0, Math.floor(seconds));
	const hours = Math.floor(total / 3600);
	const minutes = Math.floor((total % 3600) / 60);
	const secs = total % 60;
	return hours > 0
		? `${hours}:${String(minutes).padStart(2, '0')}:${String(secs).padStart(2, '0')}`
		: `${minutes}:${String(secs).padStart(2, '0')}`;
}

/** Extracts a human-readable message from an unknown thrown value. */
export function errorMessage(error: unknown): string {
	if (typeof error === 'string') return error.trim() || 'Something went wrong.';
	if (error instanceof Error) return error.message.trim() || 'Something went wrong.';
	if (error && typeof error === 'object' && 'message' in error) {
		const message = (error as { message?: unknown }).message;
		if (typeof message === 'string' && message.trim()) return message.trim();
	}
	try {
		const text = JSON.stringify(error);
		if (text && text !== '{}' && text !== 'null') return text;
	} catch {
		// Fall through to String().
	}
	return 'Something went wrong.';
}

/**
 * Builds the public invite URL for the active tunnel by combining the tunnel
 * origin with the `/join` path and the invite token fragment.
 */
export function publicInviteUrl(
	info: GuestServerInfo | null | undefined,
	tunnel: TunnelStatus | null | undefined
): string | null {
	if (!info || !tunnel || !tunnel.active || !tunnel.public_url) return null;
	const base = tunnel.public_url.replace(/\/+$/, '');
	const hashIndex = info.invite_url.indexOf('#');
	const fragment = hashIndex >= 0 ? info.invite_url.slice(hashIndex) : '';
	return `${base}/join${fragment}`;
}

function text(value: unknown, fallback = ''): string {
	if (typeof value === 'string' && value.trim()) return value.trim();
	if (typeof value === 'number' && Number.isFinite(value)) return String(value);
	return fallback;
}

function humanize(value: string): string {
	return value
		.replaceAll('_', ' ')
		.replaceAll('-', ' ')
		.replace(/\b\w/g, (letter) => letter.toUpperCase());
}

/** Turns an audit event into a short, readable line for the diagnostics list. */
export function auditSummary(event: AuditEntry['event']): string {
	const type = typeof event?.type === 'string' ? event.type : '';
	switch (type) {
		case 'join_requested':
			return `Join requested by ${text(event.participant, 'a guest')}`;
		case 'join_admitted':
			return `Guest admitted: ${text(event.participant, 'guest')}`;
		case 'join_rejected':
			return `Join request declined: ${text(event.participant, 'guest')}`;
		case 'proposal_submitted':
			return `Track added to the queue by ${text(event.participant, 'a guest')}`;
		case 'vote_opened':
			return `Skip vote opened · ${text(event.eligible_voters, '?')} eligible`;
		case 'vote_cast': {
			const choice = text(event.choice, 'vote').toLowerCase();
			return `Skip vote ballot cast: ${choice === 'yes' ? 'Yes' : choice === 'no' ? 'No' : humanize(choice)}`;
		}
		case 'vote_resolved': {
			const outcome = text(event.outcome, 'resolved').toLowerCase();
			return `Skip vote ${outcome}`;
		}
		case 'motion_expired':
			return 'Skip vote expired';
		case 'host_override': {
			const action = event.action as { type?: unknown } | undefined;
			const kind = text(action?.type, 'action');
			if (kind === 'skip_current' || kind === 'host_skip') return 'Host skipped the current track';
			return `Host action: ${humanize(kind)}`;
		}
		case 'party_started':
			return 'Party started';
		case 'party_stopped':
			return 'Party stopped';
		case 'participant_kicked':
			return `Guest removed: ${text(event.participant, 'guest')}`;
		case 'join_policy_changed':
			return `Join policy set to ${humanize(text(event.policy, 'updated'))}`;
		default:
			return type ? humanize(type) : 'Event';
	}
}
