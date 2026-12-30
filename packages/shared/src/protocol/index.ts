import { cleanArtist, cleanText, safeSameOriginPath } from '../text';
import type { QualityInfoLike, QualityTier, SearchOrigin } from '../search/normalize';

export type JoinPolicy = 'open' | 'approval_required' | 'closed';
export type VoteOutcome = 'open' | 'passed' | 'rejected' | 'expired';
export type SkipVoteChoice = 'yes' | 'no';

export interface GuestQualityInfo extends QualityInfoLike {
	tier: QualityTier;
	codec?: string | null;
	container?: string | null;
	bitrate_kbps?: number | null;
	protocol?: string | null;
}

export interface GuestSearchSource {
	provider: string;
	source_id: string;
	cached: boolean;
	origin?: SearchOrigin | null;
	quality?: GuestQualityInfo | null;
}

export interface GuestSearchItem {
	provider: string;
	source_id: string;
	title: string;
	artist: string | null;
	duration_secs: number | null;
	thumbnail_url: string | null;
	cached: boolean;
	origin: SearchOrigin | null;
	local: boolean;
	album: string | null;
	album_artist: string | null;
	track_number: number | null;
	year: number | null;
	merge_key: string;
	sources: GuestSearchSource[];
	quality: GuestQualityInfo | null;
}

export interface GuestSearchDurationFilter {
	enabled: boolean;
	minutes: number;
}

export interface GuestSearchResponse {
	results: GuestSearchItem[];
	next_cursor: string | null;
	artist_filter: string | null;
	duration_filter: GuestSearchDurationFilter | null;
}

export interface GuestSuggestion {
	kind: 'artist' | 'query';
	text: string;
	artist: string | null;
	provider: string | null;
	icon_url: string | null;
	cached: boolean;
	local: boolean;
}

export interface GuestQualityItem {
	provider: string;
	source_id: string;
}

export interface GuestQualityResultItem {
	provider: string;
	source_id: string;
	status: 'resolved' | 'unavailable' | 'unsupported';
	quality: GuestQualityInfo | null;
}

export interface GuestQualityResponse {
	results: GuestQualityResultItem[];
}

export interface GuestTrackBadges {
	cached: boolean;
	origin: SearchOrigin | null;
}

export interface GuestPlaybackView {
	playback_id: string | null;
	playing: boolean;
	paused: boolean;
	preparing: boolean;
	position_secs: number | null;
	duration_secs: number | null;
	prepare_progress: number | null;
}

export interface GuestWaveformView {
	playback_id: string | null;
	peaks: number[];
}

export interface GuestPresence {
	participant: string;
	display_name: string;
	online: boolean;
	last_seen_secs: number | null;
}

export interface GuestInviteView {
	lan_invite_url: string;
	public_invite_url: string | null;
	lan_qr_svg: string;
	public_qr_svg: string | null;
}

export interface GuestSyncView {
	server_instance_id: string;
	snapshot: PartySnapshot;
	playback: GuestPlaybackView;
	waveform: GuestWaveformView | null;
	presence: GuestPresence[];
	invite: GuestInviteView;
}

export interface PendingJoinView {
	participant: string;
	display_name: string;
	sequence: number;
}

export interface MemberView {
	participant: string;
	display_name: string;
	pending_count: number;
	played_count: number;
	is_host: boolean;
}

export interface PendingProposalView {
	participant: string;
	display_name: string;
	proposal_id: string;
	title: string;
	submitted_seq: number;
	provider: string;
	source_id: string;
	played_count: number;
	round: number;
	bpm: number | null;
	style_tags: string[];
	analysis_confidence: number;
	artist: string | null;
	cached: boolean;
	origin: SearchOrigin | null;
	auto_filled: boolean;
}

export interface PlaybackView {
	playback_id: string;
	round: number;
	participant: string;
	display_name: string | null;
	title: string;
	provider: string;
	source_id: string;
	played_count: number;
	like_count: number;
	liked_by: string[];
	artist: string | null;
	cached: boolean;
	origin: SearchOrigin | null;
	auto_filled: boolean;
}

export interface PlaybackHistoryEntry {
	playback_id: string;
	round: number;
	participant: string;
	display_name: string | null;
	title: string;
	provider: string;
	source_id: string;
	outcome: string;
	artist: string | null;
	cached: boolean;
	origin: SearchOrigin | null;
	auto_filled: boolean;
}

export interface SkipView {
	playback_id: string;
	outcome: VoteOutcome;
	eligible_voters: number;
	eligible_participants: string[];
	yes_votes: number;
	no_votes: number;
	votes_cast: number;
	open: boolean;
	host_vote: SkipVoteChoice | null;
	requested_by: string | null;
	requested_by_name: string | null;
}

export interface RoundView {
	number: number;
	eligible_order: string[];
}

export interface AuditEntry {
	sequence: number;
	event: Record<string, unknown>;
}

export interface PartySnapshot {
	party_name: string;
	join_policy: JoinPolicy;
	pending_joins: PendingJoinView[];
	members: MemberView[];
	pending_proposals: PendingProposalView[];
	current_round: RoundView | null;
	current_playback: PlaybackView | null;
	history: PlaybackHistoryEntry[];
	skip: SkipView | null;
	audit: AuditEntry[];
	host_label: string;
}

export interface GuestLyricsLine {
	time_secs: number | null;
	text: string;
}

export interface GuestLyrics {
	status: 'synced' | 'plain' | 'instrumental' | 'not_found';
	source: string;
	track_name: string | null;
	artist_name: string | null;
	lines: GuestLyricsLine[];
}

export interface JoinedMessage {
	type: 'joined';
	participant: string;
	display_name: string;
	pending: boolean;
	role: string;
}

export interface ErrorMessage {
	type: 'error';
	message: string;
}

export type ServerMessage =
	| { type: 'sync'; protocol: number; data: GuestSyncView }
	| { type: 'snapshot'; data: PartySnapshot }
	| { type: 'playback'; data: GuestPlaybackView }
	| { type: 'waveform'; data: GuestWaveformView }
	| { type: 'presence'; data: GuestPresence[] }
	| { type: 'invite'; data: GuestInviteView }
	| ErrorMessage
	| JoinedMessage;

export interface MeResponse {
	participant: string | null;
}

export interface SessionResponse {
	ok: boolean;
}

export interface ErrorResponse {
	ok?: boolean;
	error: string;
	code: string | null;
}

export interface SuggestResponse {
	suggestions: GuestSuggestion[];
}

export const WS_CLOSE_PARTY_STOPPED = 4001;
export const WS_CLOSE_SESSION_ENDED = 4003;
export const WS_CLOSE_STALE_HEARTBEAT = 4004;

type JsonRecord = Record<string, unknown>;

function record(value: unknown): JsonRecord | null {
	return value && typeof value === 'object' && !Array.isArray(value) ? (value as JsonRecord) : null;
}

function stringValue(value: unknown, maxChars = 500): string {
	const clean = cleanText(value);
	if (!clean) return '';
	const chars = Array.from(clean);
	return chars.length > maxChars ? chars.slice(0, maxChars).join('') : chars.join('');
}

function nullableString(value: unknown, maxChars = 500): string | null {
	const clean = stringValue(value, maxChars);
	return clean || null;
}

function requiredString(value: unknown, maxChars = 500): string | null {
	return nullableString(value, maxChars);
}

function finite(value: unknown): number | null {
	return typeof value === 'number' && Number.isFinite(value) ? value : null;
}

function nonNegativeInt(value: unknown, fallback = 0): number {
	const n = finite(value);
	return n != null && n >= 0 ? Math.floor(n) : fallback;
}

function nullableNonNegativeInt(value: unknown): number | null {
	const n = finite(value);
	return n != null && n >= 0 ? Math.floor(n) : null;
}

function booleanValue(value: unknown): boolean {
	return value === true;
}

function originValue(value: unknown): SearchOrigin | null {
	return value === 'cache' || value === 'folder' ? value : null;
}

function providerValue(value: unknown, sourceId?: unknown): string {
	const provider = stringValue(value, 32).toLowerCase();
	if (provider) return provider;
	const id = typeof sourceId === 'string' ? sourceId.trim() : '';
	return /^\d+$/.test(id) ? 'soundcloud' : 'youtube';
}

export function parseQualityInfo(raw: unknown): GuestQualityInfo | null {
	const source = record(raw);
	if (!source) return null;
	const tierValues = new Set(['lossless', 'high', 'medium', 'low', 'unknown']);
	const rawTier = stringValue(source.tier, 16).toLowerCase();
	const tier = (tierValues.has(rawTier) ? rawTier : 'unknown') as QualityTier;
	const cleanField = (value: unknown, max: number): string | null => {
		const clean = stringValue(value, max).toLowerCase();
		return clean || null;
	};
	const codec = cleanField(source.codec, 32);
	const container = cleanField(source.container, 16);
	const protocol = cleanField(source.protocol, 32);
	let bitrate_kbps: number | null = null;
	const rawBitrate = finite(source.bitrate_kbps);
	if (rawBitrate != null) {
		const rounded = Math.round(rawBitrate);
		if (rounded >= 1 && rounded <= 10000) bitrate_kbps = rounded;
	}
	if (tier === 'unknown' && !codec && !container && !protocol && bitrate_kbps == null) return null;
	return { tier, codec, container, bitrate_kbps, protocol };
}

function parseSearchSource(raw: unknown): GuestSearchSource | null {
	const source = record(raw);
	if (!source) return null;
	const sourceId = requiredString(source.source_id ?? source.sourceId, 256);
	if (!sourceId) return null;
	return {
		provider: providerValue(source.provider, sourceId),
		source_id: sourceId,
		cached: booleanValue(source.cached),
		origin: originValue(source.origin),
		quality: parseQualityInfo(source.quality)
	};
}

export function parseSearchItem(raw: unknown): GuestSearchItem | null {
	const source = record(raw);
	if (!source) return null;
	const sourceId = requiredString(source.source_id ?? source.sourceId, 256);
	const title = requiredString(source.title, 500);
	if (!sourceId || !title) return null;
	const provider = providerValue(source.provider, sourceId);
	const origin = originValue(source.origin);
	const artist = cleanArtist(source.artist ?? source.author);
	const sources: GuestSearchSource[] = [];
	if (Array.isArray(source.sources)) {
		for (const entry of source.sources.slice(0, 16)) {
			const parsed = parseSearchSource(entry);
			if (parsed) sources.push(parsed);
		}
	}
	const thumbnail =
		nullableString(source.thumbnail_url, 512) &&
		(safeSameOriginPath(source.thumbnail_url) || source.thumbnail_url)
			? stringValue(source.thumbnail_url, 512) || null
			: null;
	return {
		provider,
		source_id: sourceId,
		title,
		artist,
		duration_secs:
			finite(source.duration_secs) != null && (finite(source.duration_secs) as number) >= 0
				? finite(source.duration_secs)
				: null,
		thumbnail_url: thumbnail,
		cached: booleanValue(source.cached),
		origin,
		local: booleanValue(source.local) || origin === 'folder' || provider === 'local',
		album: nullableString(source.album, 300),
		album_artist: nullableString(source.album_artist, 300),
		track_number: nullableNonNegativeInt(source.track_number),
		year: nullableNonNegativeInt(source.year),
		merge_key: stringValue(source.merge_key, 256) || `${provider}:${sourceId}`,
		sources,
		quality: parseQualityInfo(source.quality)
	};
}

export function parseSearchResponse(raw: unknown): GuestSearchResponse {
	const source = record(raw);
	const results: GuestSearchItem[] = [];
	if (source && Array.isArray(source.results)) {
		for (const entry of source.results.slice(0, 200)) {
			const parsed = parseSearchItem(entry);
			if (parsed) results.push(parsed);
		}
	}
	const duration = record(source?.duration_filter);
	let durationFilter: GuestSearchDurationFilter | null = null;
	if (duration) {
		const minutes = finite(duration.minutes);
		durationFilter = {
			enabled: typeof duration.enabled === 'boolean' ? duration.enabled : true,
			minutes: minutes != null && minutes > 0 ? Math.max(1, Math.min(240, Math.round(minutes))) : 8
		};
	}
	return {
		results,
		next_cursor: nullableString(source?.next_cursor, 1024),
		artist_filter: cleanArtist(source?.artist_filter),
		duration_filter: durationFilter
	};
}

export function parseSuggestion(raw: unknown): GuestSuggestion | null {
	if (typeof raw === 'string') {
		const text = stringValue(raw, 200);
		return text
			? {
					kind: 'query',
					text,
					artist: null,
					provider: null,
					icon_url: null,
					cached: false,
					local: false
				}
			: null;
	}
	const source = record(raw);
	if (!source) return null;
	const rawText = source.text ?? source.label ?? source.query;
	const artist = cleanArtist(source.artist);
	const text = stringValue(rawText, 200) || artist || '';
	if (!text) return null;
	const kind = stringValue(source.kind, 16).toLowerCase() === 'artist' ? 'artist' : 'query';
	const rawProvider = stringValue(source.provider, 32).toLowerCase();
	const provider =
		rawProvider === 'youtube' || rawProvider === 'soundcloud' || rawProvider === 'local'
			? rawProvider
			: null;
	const icon = safeSameOriginPath(source.icon_url);
	return {
		kind,
		text,
		artist: kind === 'artist' ? (artist ?? text) : artist,
		provider,
		icon_url: icon,
		cached: booleanValue(source.cached),
		local: booleanValue(source.local) || provider === 'local'
	};
}

export function parseSuggestions(raw: unknown): GuestSuggestion[] {
	let list: unknown = raw;
	if (raw && !Array.isArray(raw) && typeof raw === 'object' && 'suggestions' in raw) {
		list = (raw as JsonRecord).suggestions;
	}
	if (!Array.isArray(list)) return [];
	const suggestions: GuestSuggestion[] = [];
	const seen = new Set<string>();
	for (const entry of list.slice(0, 32)) {
		const parsed = parseSuggestion(entry);
		if (!parsed) continue;
		const key =
			parsed.kind === 'artist'
				? `artist:${(parsed.artist ?? parsed.text).toLowerCase()}`
				: `query:${parsed.text.toLowerCase()}`;
		if (seen.has(key)) continue;
		seen.add(key);
		suggestions.push(parsed);
		if (suggestions.length >= 8) break;
	}
	return suggestions;
}

export function parseQualityResult(raw: unknown): GuestQualityResultItem | null {
	const source = record(raw);
	if (!source) return null;
	const sourceId = requiredString(source.source_id ?? source.sourceId, 256);
	if (!sourceId) return null;
	const provider = providerValue(source.provider, sourceId);
	const statusRaw = stringValue(source.status, 32).toLowerCase();
	const status =
		statusRaw === 'resolved' || statusRaw === 'unsupported' ? statusRaw : 'unavailable';
	const quality = status === 'resolved' ? parseQualityInfo(source.quality) : null;
	return {
		provider,
		source_id: sourceId,
		status: status === 'resolved' && !quality ? 'unavailable' : status,
		quality: status === 'resolved' ? quality : null
	};
}

export function parseQualityResponse(raw: unknown): GuestQualityResponse {
	const source = record(raw);
	const results: GuestQualityResultItem[] = [];
	if (source && Array.isArray(source.results)) {
		for (const entry of source.results.slice(0, 200)) {
			const parsed = parseQualityResult(entry);
			if (parsed) results.push(parsed);
		}
	}
	return { results };
}

export function parsePlayback(raw: unknown): GuestPlaybackView | null {
	const source = record(raw);
	if (!source) return null;
	const prepare = finite(source.prepare_progress);
	const position = finite(source.position_secs);
	const duration = finite(source.duration_secs);
	return {
		playback_id: nullableString(source.playback_id, 128),
		playing: booleanValue(source.playing),
		paused: booleanValue(source.paused),
		preparing: booleanValue(source.preparing),
		position_secs: position != null && position >= 0 ? position : null,
		duration_secs: duration != null && duration >= 0 ? duration : null,
		prepare_progress: prepare != null ? Math.max(0, Math.min(1, prepare)) : null
	};
}

export function parseWaveform(raw: unknown): GuestWaveformView {
	const source = record(raw);
	const peaks: number[] = [];
	if (source && Array.isArray(source.peaks)) {
		for (const value of source.peaks.slice(0, 4096)) {
			const n = finite(value);
			if (n != null) peaks.push(Math.max(0, Math.min(1, n)));
		}
	}
	return {
		playback_id: nullableString(source?.playback_id, 128),
		peaks
	};
}

export function parsePresence(raw: unknown): GuestPresence[] {
	if (!Array.isArray(raw)) return [];
	const entries: GuestPresence[] = [];
	for (const item of raw.slice(0, 2048)) {
		const source = record(item);
		if (!source) continue;
		const participant = requiredString(source.participant, 128);
		if (!participant) continue;
		const lastSeen = finite(source.last_seen_secs);
		entries.push({
			participant,
			display_name: stringValue(source.display_name, 80) || 'Guest',
			online: booleanValue(source.online),
			last_seen_secs: lastSeen != null && lastSeen >= 0 ? Math.floor(lastSeen) : null
		});
	}
	return entries;
}

export function parseInvite(raw: unknown): GuestInviteView | null {
	const source = record(raw);
	if (!source) return null;
	const lanUrl = stringValue(source.lan_invite_url, 2048);
	if (!lanUrl) return null;
	const lanQr = typeof source.lan_qr_svg === 'string' ? source.lan_qr_svg.slice(0, 200_000) : '';
	return {
		lan_invite_url: lanUrl,
		public_invite_url: nullableString(source.public_invite_url, 2048),
		lan_qr_svg: lanQr,
		public_qr_svg:
			typeof source.public_qr_svg === 'string' && source.public_qr_svg
				? source.public_qr_svg.slice(0, 200_000)
				: null
	};
}

function parsePendingJoin(raw: unknown): PendingJoinView | null {
	const source = record(raw);
	const participant = requiredString(source?.participant, 128);
	const displayName = requiredString(source?.display_name, 80);
	if (!source || !participant || !displayName) return null;
	return {
		participant,
		display_name: displayName,
		sequence: nonNegativeInt(source.sequence)
	};
}

function parseMember(raw: unknown): MemberView | null {
	const source = record(raw);
	const participant = requiredString(source?.participant, 128);
	const displayName = requiredString(source?.display_name, 80);
	if (!source || !participant || !displayName) return null;
	return {
		participant,
		display_name: displayName,
		pending_count: nonNegativeInt(source.pending_count),
		played_count: nonNegativeInt(source.played_count),
		is_host: booleanValue(source.is_host) || participant === 'host'
	};
}

function parsePendingProposal(raw: unknown): PendingProposalView | null {
	const source = record(raw);
	if (!source) return null;
	const participant = requiredString(source.participant, 128);
	const proposalId = requiredString(source.proposal_id, 128);
	const title = requiredString(source.title, 500);
	if (!participant || !proposalId || !title) return null;
	const sourceId = typeof source.source_id === 'string' ? stringValue(source.source_id, 256) : '';
	const provider = providerValue(source.provider, sourceId);
	const rawRound = finite(source.round);
	const styleTags = Array.isArray(source.style_tags)
		? source.style_tags
				.slice(0, 16)
				.map((tag) => stringValue(tag, 40))
				.filter(Boolean)
		: [];
	const rawBpm = finite(source.bpm);
	return {
		participant,
		display_name: stringValue(source.display_name, 80) || 'Guest',
		proposal_id: proposalId,
		title,
		submitted_seq: nonNegativeInt(source.submitted_seq),
		provider,
		source_id: sourceId,
		played_count: nonNegativeInt(source.played_count),
		round: rawRound != null && rawRound >= 1 ? Math.floor(rawRound) : 1,
		bpm: rawBpm != null && rawBpm > 0 ? rawBpm : null,
		style_tags: styleTags,
		analysis_confidence: Math.max(0, Math.min(1, finite(source.analysis_confidence) ?? 0)),
		artist: cleanArtist(source.artist ?? source.author),
		cached: booleanValue(source.cached),
		origin: originValue(source.origin),
		auto_filled: booleanValue(source.auto_filled)
	};
}

function parseHistoryEntry(raw: unknown): PlaybackHistoryEntry | null {
	const source = record(raw);
	if (!source) return null;
	const playbackId = requiredString(source.playback_id, 128);
	const title = requiredString(source.title, 500);
	if (!playbackId || !title) return null;
	const sourceId = stringValue(source.source_id, 256);
	return {
		playback_id: playbackId,
		round: nonNegativeInt(source.round, 1),
		participant: stringValue(source.participant, 128),
		display_name: nullableString(source.display_name, 80),
		title,
		provider: providerValue(source.provider, sourceId),
		source_id: sourceId,
		outcome: stringValue(source.outcome, 40) || 'completed',
		artist: cleanArtist(source.artist ?? source.author),
		cached: booleanValue(source.cached),
		origin: originValue(source.origin),
		auto_filled: booleanValue(source.auto_filled)
	};
}

function parsePlaybackSnapshot(raw: unknown): PlaybackView | null {
	const source = record(raw);
	if (!source) return null;
	const playbackId = requiredString(source.playback_id, 128);
	const title = requiredString(source.title, 500);
	if (!playbackId || !title) return null;
	const sourceId = typeof source.source_id === 'string' ? stringValue(source.source_id, 256) : '';
	const provider = providerValue(source.provider, sourceId);
	const likedBy = Array.isArray(source.liked_by)
		? source.liked_by
				.slice(0, 2048)
				.map((entry) => stringValue(entry, 128))
				.filter(Boolean)
		: [];
	const rawRound = finite(source.round);
	return {
		playback_id: playbackId,
		round: rawRound != null && rawRound >= 1 ? Math.floor(rawRound) : 1,
		participant: stringValue(source.participant, 128),
		display_name: nullableString(source.display_name, 80),
		title,
		provider,
		source_id: sourceId,
		played_count: nonNegativeInt(source.played_count),
		like_count: nonNegativeInt(source.like_count),
		liked_by: likedBy,
		artist: cleanArtist(source.artist ?? source.author),
		cached: booleanValue(source.cached),
		origin: originValue(source.origin),
		auto_filled: booleanValue(source.auto_filled)
	};
}

function parseSkip(raw: unknown): SkipView | null {
	const source = record(raw);
	if (!source) return null;
	const playbackId = requiredString(source.playback_id, 128);
	if (!playbackId) return null;
	const rawOutcome = stringValue(source.outcome, 20);
	const outcome: VoteOutcome =
		rawOutcome === 'open' ||
		rawOutcome === 'passed' ||
		rawOutcome === 'rejected' ||
		rawOutcome === 'expired'
			? rawOutcome
			: 'open';
	const eligibleParticipants = Array.isArray(source.eligible_participants)
		? source.eligible_participants
				.slice(0, 2048)
				.map((entry) => stringValue(entry, 128))
				.filter(Boolean)
		: [];
	const hostVote =
		source.host_vote === 'yes' || source.host_vote === 'no' ? source.host_vote : null;
	return {
		playback_id: playbackId,
		outcome,
		eligible_voters: nonNegativeInt(source.eligible_voters),
		eligible_participants: eligibleParticipants,
		yes_votes: nonNegativeInt(source.yes_votes),
		no_votes: nonNegativeInt(source.no_votes),
		votes_cast: nonNegativeInt(source.votes_cast),
		open: typeof source.open === 'boolean' ? source.open : outcome === 'open',
		host_vote: hostVote,
		requested_by: nullableString(source.requested_by, 128),
		requested_by_name: nullableString(source.requested_by_name, 80)
	};
}

export function parseSnapshot(raw: unknown): PartySnapshot | null {
	const source = record(raw);
	if (!source) return null;
	const partyName = stringValue(source.party_name, 120) || 'Party Player';
	const rawPolicy = stringValue(source.join_policy, 32);
	const joinPolicy: JoinPolicy =
		rawPolicy === 'open' || rawPolicy === 'approval_required' || rawPolicy === 'closed'
			? rawPolicy
			: 'open';
	const pendingJoins: PendingJoinView[] = [];
	if (Array.isArray(source.pending_joins)) {
		for (const entry of source.pending_joins.slice(0, 512)) {
			const parsed = parsePendingJoin(entry);
			if (parsed) pendingJoins.push(parsed);
		}
	}
	const members: MemberView[] = [];
	if (Array.isArray(source.members)) {
		for (const entry of source.members.slice(0, 2048)) {
			const parsed = parseMember(entry);
			if (parsed) members.push(parsed);
		}
	}
	const pendingProposals: PendingProposalView[] = [];
	if (Array.isArray(source.pending_proposals)) {
		for (const entry of source.pending_proposals.slice(0, 2048)) {
			const parsed = parsePendingProposal(entry);
			if (parsed) pendingProposals.push(parsed);
		}
	}
	const rawRound = record(source.current_round);
	const currentRound: RoundView | null = rawRound
		? {
				number: nonNegativeInt(rawRound.number, 1),
				eligible_order: Array.isArray(rawRound.eligible_order)
					? rawRound.eligible_order
							.slice(0, 2048)
							.map((entry) => stringValue(entry, 128))
							.filter(Boolean)
					: []
			}
		: null;
	const history: PlaybackHistoryEntry[] = [];
	if (Array.isArray(source.history)) {
		for (const entry of source.history.slice(0, 256)) {
			const parsed = parseHistoryEntry(entry);
			if (parsed) history.push(parsed);
		}
	}
	const audit: AuditEntry[] = [];
	if (Array.isArray(source.audit)) {
		for (const entry of source.audit.slice(-200)) {
			const item = record(entry);
			if (!item) continue;
			const event = record(item.event);
			if (!event) continue;
			audit.push({ sequence: nonNegativeInt(item.sequence), event });
		}
	}
	return {
		party_name: partyName,
		join_policy: joinPolicy,
		pending_joins: pendingJoins,
		members,
		pending_proposals: pendingProposals,
		current_round: currentRound,
		current_playback: parsePlaybackSnapshot(source.current_playback),
		history,
		skip: parseSkip(source.skip),
		audit,
		host_label: stringValue(source.host_label, 24) || 'Host'
	};
}

export function parseSync(raw: unknown): GuestSyncView | null {
	const source = record(raw);
	if (!source) return null;
	const snapshot = parseSnapshot(source.snapshot);
	if (!snapshot) return null;
	const playback = parsePlayback(source.playback) ?? {
		playback_id: null,
		playing: false,
		paused: false,
		preparing: false,
		position_secs: null,
		duration_secs: null,
		prepare_progress: null
	};
	const waveform = source.waveform == null ? null : parseWaveform(source.waveform);
	const presence = parsePresence(source.presence);
	const invite = parseInvite(source.invite) ?? {
		lan_invite_url: '',
		public_invite_url: null,
		lan_qr_svg: '',
		public_qr_svg: null
	};
	return {
		server_instance_id: stringValue(source.server_instance_id, 128),
		snapshot,
		playback,
		waveform,
		presence,
		invite
	};
}

export function parseLyrics(raw: unknown): GuestLyrics | null {
	const source = record(raw);
	if (!source) return null;
	const rawStatus = stringValue(source.status, 20);
	const status: GuestLyrics['status'] =
		rawStatus === 'synced' ||
		rawStatus === 'plain' ||
		rawStatus === 'instrumental' ||
		rawStatus === 'not_found'
			? rawStatus
			: 'not_found';
	const lines: GuestLyricsLine[] = [];
	if (Array.isArray(source.lines)) {
		for (const entry of source.lines.slice(0, 1200)) {
			const line = record(entry);
			if (!line) continue;
			const text = stringValue(line.text ?? '', 500);
			if (!text) continue;
			const time = finite(line.time_secs);
			lines.push({ time_secs: time != null && time >= 0 ? time : null, text });
		}
	}
	if (status === 'instrumental' || status === 'not_found') {
		return {
			status,
			source: stringValue(source.source, 80) || 'LRCLIB',
			track_name: nullableString(source.track_name, 200),
			artist_name: nullableString(source.artist_name, 200),
			lines: []
		};
	}
	if (lines.length === 0) {
		return {
			status: 'not_found',
			source: stringValue(source.source, 80) || 'LRCLIB',
			track_name: nullableString(source.track_name, 200),
			artist_name: nullableString(source.artist_name, 200),
			lines: []
		};
	}
	const hasTimed = lines.some((line) => line.time_secs != null);
	return {
		status: status === 'synced' && hasTimed ? 'synced' : 'plain',
		source: stringValue(source.source, 80) || 'LRCLIB',
		track_name: nullableString(source.track_name, 200),
		artist_name: nullableString(source.artist_name, 200),
		lines
	};
}

export function parseMe(raw: unknown): MeResponse {
	const source = record(raw);
	return { participant: nullableString(source?.participant, 128) };
}

export function parseSessionResponse(raw: unknown): SessionResponse {
	const source = record(raw);
	return { ok: source?.ok === true };
}

export function parseErrorResponse(raw: unknown): ErrorResponse {
	const source = record(raw);
	return {
		ok: source?.ok === false ? false : undefined,
		error: stringValue(source?.error, 300) || 'Request failed',
		code: nullableString(source?.code, 64)
	};
}

export function parseServerMessage(raw: unknown): ServerMessage | null {
	let payload: unknown = raw;
	if (typeof raw === 'string') {
		try {
			payload = JSON.parse(raw) as unknown;
		} catch {
			return null;
		}
	}
	const message = record(payload);
	if (!message) return null;
	const type = typeof message.type === 'string' ? message.type : '';
	switch (type) {
		case 'sync': {
			const protocol = finite(message.protocol);
			const data = parseSync(message.data);
			if (!data || protocol == null) return null;
			return { type: 'sync', protocol: Math.floor(protocol), data };
		}
		case 'snapshot': {
			const data = parseSnapshot(message.data);
			return data ? { type: 'snapshot', data } : null;
		}
		case 'playback': {
			const data = parsePlayback(message.data);
			return data ? { type: 'playback', data } : null;
		}
		case 'waveform':
			return { type: 'waveform', data: parseWaveform(message.data) };
		case 'presence': {
			if (!Array.isArray(message.data)) return null;
			return { type: 'presence', data: parsePresence(message.data) };
		}
		case 'invite': {
			const data = parseInvite(message.data);
			return data ? { type: 'invite', data } : null;
		}
		case 'error':
			return {
				type: 'error',
				message: stringValue(message.message, 400) || 'Something went wrong'
			};
		case 'joined': {
			const participant = requiredString(message.participant, 128);
			if (!participant) return null;
			return {
				type: 'joined',
				participant,
				display_name: stringValue(message.display_name, 80) || 'Guest',
				pending: booleanValue(message.pending),
				role:
					stringValue(message.role, 32) || (booleanValue(message.pending) ? 'pending' : 'member')
			};
		}
		default:
			return null;
	}
}

export function isServerMessage(raw: unknown): raw is ServerMessage {
	return parseServerMessage(raw) !== null;
}

export function isGuestSyncView(raw: unknown): raw is GuestSyncView {
	return parseSync(raw) !== null;
}

export function isPartySnapshot(raw: unknown): raw is PartySnapshot {
	return parseSnapshot(raw) !== null;
}

export function isGuestSearchResponse(raw: unknown): raw is GuestSearchResponse {
	return record(raw) !== null && Array.isArray(record(raw)?.results);
}

export function parseThumbnailUrl(
	provider: string | null | undefined,
	sourceId: string | null | undefined
): string {
	const safeProvider = providerValue(provider, sourceId);
	const id = typeof sourceId === 'string' ? sourceId.trim() : '';
	if (!id) return '';
	if (safeProvider !== 'youtube' && safeProvider !== 'soundcloud') return '';
	return `/api/thumbnail/${encodeURIComponent(safeProvider)}/${encodeURIComponent(id)}`;
}

export function formatQualityLabel(quality: GuestQualityInfo | null | undefined): string {
	if (!quality) return '';
	const tier = quality.tier ?? 'unknown';
	const codec = stringValue(quality.codec, 32).toUpperCase();
	const container = stringValue(quality.container, 16).toUpperCase();
	const protocol = stringValue(quality.protocol, 32).toUpperCase();
	const bitrate =
		typeof quality.bitrate_kbps === 'number' &&
		Number.isFinite(quality.bitrate_kbps) &&
		quality.bitrate_kbps > 0
			? Math.round(quality.bitrate_kbps)
			: null;
	let label = '';
	if (tier === 'lossless') label = codec ? `${codec} lossless` : 'Lossless';
	else if (codec && bitrate) label = `${codec} ${bitrate} kbps`;
	else if (bitrate) label = `${bitrate} kbps`;
	else if (codec) label = codec;
	else if (container) label = container;
	else if (tier === 'high') label = 'High quality';
	else if (tier === 'medium') label = 'Medium quality';
	else if (tier === 'low') label = 'Low quality';
	if (!label) return '';
	if (codec && container && container !== codec && (container === 'M4A' || container === 'MP4')) {
		label = `${label} ${container}`;
	}
	if (protocol === 'HLS' || protocol === 'M3U8') label = `HLS ${label}`;
	else if (protocol === 'DASH') label = `DASH ${label}`;
	return label;
}
