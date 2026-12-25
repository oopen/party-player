import { invoke } from '@tauri-apps/api/core';

export type JoinPolicy = 'open' | 'approval_required' | 'closed';
export type VoteOutcome = 'open' | 'passed' | 'rejected' | 'expired';
export type SkipVoteChoice = 'yes' | 'no';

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

export interface PlaybackStatus {
	playing: boolean;
	paused: boolean;
	path: string | null;
	position_secs: number | null;
	volume: number;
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
	event: Record<string, unknown> & { type: string };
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

export interface ToolchainComponentStatus {
	id: string;
	active_version: string;
	target: string;
	dir: string;
	previous_version: string | null;
	binaries: string[];
}

export interface ToolchainStatus {
	root: string;
	updates_frozen: boolean;
	components: ToolchainComponentStatus[];
	error: string | null;
}

export interface AppInfo {
	name: string;
	version: string;
	target: string;
}

export interface YouTubeSearchResult {
	provider: string;
	source_id: string;
	title: string;
	author: string | null;
	duration_secs: number | null;
	url: string | null;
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

export interface GuestServerStatus {
	running: boolean;
	info: GuestServerInfo | null;
	tunnel: TunnelStatus;
}

export const getSnapshot = () => invoke<PartySnapshot>('get_snapshot');
export const requestJoin = (displayName: string) =>
	invoke<PartySnapshot>('request_join', { displayName });
export const approveJoin = (participant: string) =>
	invoke<PartySnapshot>('approve_join', { participant });
export const rejectJoin = (participant: string) =>
	invoke<PartySnapshot>('reject_join', { participant });
export const setJoinPolicy = (policy: JoinPolicy) =>
	invoke<PartySnapshot>('set_join_policy', { policy });
export const submitProposal = (participant: string, title: string) =>
	invoke<PartySnapshot>('submit_proposal', { participant, title });
export const queueYouTubeResult = (participant: string, sourceId: string, title: string) =>
	invoke<PartySnapshot>('queue_youtube_result', { participant, sourceId, title });
export const startNextRound = () => invoke<PartySnapshot>('start_next_round');
export const nextTurn = () => invoke<PartySnapshot>('next_turn');
export const openSkipMotion = (elapsedSecs: number) =>
	invoke<PartySnapshot>('open_skip_motion', { elapsedSecs });
export const castVote = (voter: string, choice: SkipVoteChoice) =>
	invoke<PartySnapshot>('cast_vote', { voter, choice });
export const hostSkipCurrent = () => invoke<PartySnapshot>('host_skip_current');
export const getToolchainStatus = () => invoke<ToolchainStatus>('get_toolchain_status');
export const getAppInfo = () => invoke<AppInfo>('get_app_info');
export const searchYouTube = (query: string, limit = 8) =>
	invoke<YouTubeSearchResult[]>('search_youtube', { query, limit });
export const playCurrent = () => invoke<PlaybackStatus>('play_current');
export const stopPlayback = (fadeOutSecs = 2) =>
	invoke<PlaybackStatus>('stop_playback', { fadeOutSecs });
export const getPlaybackStatus = () => invoke<PlaybackStatus>('get_playback_status');
export const openKioskWindow = () => invoke<void>('open_kiosk_window');
export const getGuestServerStatus = () => invoke<GuestServerStatus>('get_guest_server_status');
export const startGuestServer = () => invoke<GuestServerStatus>('start_guest_server');
export const stopGuestServer = () => invoke<GuestServerStatus>('stop_guest_server');
export const startTunnel = () => invoke<GuestServerStatus>('start_tunnel');
export const stopTunnel = () => invoke<GuestServerStatus>('stop_tunnel');

export function formatDuration(seconds: number | null): string {
	if (seconds == null) return '—';
	const total = Math.max(0, Math.round(seconds));
	const hours = Math.floor(total / 3600);
	const minutes = Math.floor((total % 3600) / 60);
	const secs = total % 60;
	return hours > 0
		? `${hours}:${String(minutes).padStart(2, '0')}:${String(secs).padStart(2, '0')}`
		: `${minutes}:${String(secs).padStart(2, '0')}`;
}

export function errorMessage(error: unknown): string {
	if (typeof error === 'string') return error;
	if (error instanceof Error) return error.message;
	try {
		return JSON.stringify(error);
	} catch {
		return String(error);
	}
}

export function auditSummary(event: AuditEntry['event']): string {
	switch (event.type) {
		case 'join_requested':
			return `Join requested by ${String(event.participant)}`;
		case 'join_admitted':
			return `Join admitted: ${String(event.participant)}`;
		case 'join_rejected':
			return `Join rejected: ${String(event.participant)}`;
		case 'proposal_submitted':
			return `Proposal ${String(event.proposal)} submitted by ${String(event.participant)}`;
		case 'vote_opened':
			return `Skip vote opened (${String(event.eligible_voters)} eligible)`;
		case 'vote_cast':
			return `Vote ${String(event.choice)} by ${String(event.voter)}`;
		case 'vote_resolved':
			return `Skip vote ${String(event.outcome)}`;
		case 'motion_expired':
			return 'Skip motion expired';
		case 'host_override': {
			const action = event.action as { type?: string } | undefined;
			return `Host override: ${action?.type ?? 'action'}`;
		}
		default:
			return event.type.replaceAll('_', ' ');
	}
}
