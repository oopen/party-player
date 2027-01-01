import {
	DEFAULT_MAX_TOASTS,
	authoritativeQueuedStatuses,
	bestQualityFromList,
	clamp01,
	createInitialSearchState,
	createSearchController,
	deriveTurnInfo,
	likeCount,
	mergeSearchResults,
	optimisticLike,
	parseSuggestions,
	parseServerMessage,
	qualityLabel,
	rollbackOptimisticLike,
	shouldShowSkipNotice,
	skipNoticeKey,
	truncate,
	type GuestPlaybackView,
	type GuestPresence,
	type GuestQualityResultItem,
	type GuestSearchItem,
	type GuestSuggestion,
	type GuestSyncView,
	type GuestWaveformView,
	type MessageKey,
	type MessageParams,
	type PartySnapshot,
	type PendingProposalView,
	type PlaybackView,
	type QualityInfoLike,
	type SearchState,
	type ServerMessage,
	type SkipView,
	type SkipVoteChoice,
	type SearchController
} from '@party-player/shared';
import {
	GuestApiError,
	exchangeInviteToken,
	fetchMe,
	fetchPlayback,
	fetchPresence,
	fetchState,
	fetchSync,
	qualityGuest,
	resolveGuestUrl,
	searchGuest,
	suggestGuest
} from './api';
import {
	SKIP_NOTICE_STORAGE_KEY,
	clearUrlFragment,
	loadStoredNickname,
	loadStoredParticipant,
	loadStoredSkipNotice,
	readInviteTokenFromHash,
	screenHref as buildScreenHref,
	storeNicknameValue,
	storeParticipantValue,
	storeSkipNoticeValue,
	tapFeedback,
	truncateProposalTitle
} from './browser';
import { registerGuestServiceWorker, type PwaRegistrationHandle } from './pwa';
import { GuestRelayController } from './relay-state.svelte';
import { ToastStore, type ToastTone } from '@party-player/ui';

export type GuestView = 'setup' | 'join' | 'pending' | 'home';
export type GuestConnectionState = 'connecting' | 'live' | 'reconnecting' | 'offline' | 'ended';

export interface GuestTranslator {
	t(key: MessageKey | string, params?: MessageParams): string;
}

const RECONNECT_BASE_MS = 1000;
const RECONNECT_MAX_MS = 20000;
const FALLBACK_POLL_MS = 5000;
const SKIP_TIMEOUT_MS = 6000;
const SKIP_NOTICE_TIMEOUT_MS = 12000;
const LIKE_TIMEOUT_MS = 6000;
const QUEUE_SUBMIT_TIMEOUT_MS = 6000;
const MAX_OUTBOUND = 32;
const DEFAULT_DURATION_MINUTES = 8;
const MAX_DURATION_MINUTES = 240;

interface SkipNoticeState {
	key: string;
	requesterName: string;
}

interface MyVoteState {
	playbackId: string;
	choice: SkipVoteChoice;
}

interface LikeRollback {
	playbackId: string;
	previous: { like_count: number; liked_by: string[] };
}

interface WsPayload {
	type: string;
	[key: string]: unknown;
}

function abortedError(): Error {
	const error = new Error('aborted');
	error.name = 'AbortError';
	return error;
}

function cleanArtistName(raw: unknown): string {
	if (typeof raw !== 'string') return '';
	const clean = raw
		.replace(/[\u0000-\u001f\u007f]/g, ' ')
		.replace(/\s+/g, ' ')
		.trim();
	if (!clean) return '';
	const chars = Array.from(clean);
	return chars.length > 200 ? '' : clean;
}

export class GuestController {
	readonly i18n: GuestTranslator;
	readonly toasts = new ToastStore({ maxToasts: DEFAULT_MAX_TOASTS, timeoutMs: 4500 });

	view = $state<GuestView>('setup');
	setupTitle = $state('');
	setupMessage = $state('');
	setupIsError = $state(false);
	connection = $state<GuestConnectionState>('connecting');
	sessionReady = $state(false);
	sessionEnded = $state(false);
	snapshot = $state<PartySnapshot | null>(null);
	playback = $state<GuestPlaybackView | null>(null);
	waveform = $state<GuestWaveformView | null>(null);
	presence = $state<GuestPresence[]>([]);
	inviteHash = $state('');
	inviteToken = $state<string | null>(null);
	myParticipantId = $state<string | null>(null);
	isMember = $state(false);
	isPending = $state(false);
	pendingJoinName = $state<string | null>(null);
	joinAttempts = $state(0);
	nickname = $state(loadStoredNickname());
	nowMs = $state(Date.now());
	myVote = $state<MyVoteState | null>(null);
	skipBusy = $state(false);
	skipNotice = $state<SkipNoticeState | null>(null);
	likeBusy = $state(false);
	submittingKeys = $state<Record<string, boolean>>({});
	queuedTracks = $state<Record<string, 'queued' | 'playing'>>({});
	searchState = $state<SearchState<GuestSearchItem>>(createInitialSearchState<GuestSearchItem>());
	searchInput = $state('');
	searchNotice = $state<string | null>(null);
	urlResolving = $state(false);
	urlError = $state<string | null>(null);
	suggestions = $state<GuestSuggestion[]>([]);
	suggestionsOpen = $state(false);
	suggestActive = $state(-1);
	artistFilter = $state<string | null>(null);
	artistFilterProvider = $state<string | null>(null);
	providerFilter = $state<'all' | 'youtube' | 'soundcloud'>('all');
	durationFilterEnabled = $state(true);
	durationFilterMinutes = $state(DEFAULT_DURATION_MINUTES);
	qualityCache = $state<Record<string, GuestQualityResultItem>>({});
	qualityPending = $state<Record<string, boolean>>({});
	updateAvailable = $state(false);
	readonly relay: GuestRelayController;

	search!: SearchController<GuestSearchItem>;

	private ws: WebSocket | null = null;
	private wsRetryMs = RECONNECT_BASE_MS;
	private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
	private fallbackTimer: ReturnType<typeof setInterval> | null = null;
	private fallbackBusy = false;
	private retryAfterMs = 0;
	private tickTimer: ReturnType<typeof setInterval> | null = null;
	private outbound: WsPayload[] = [];
	private joinTimer: ReturnType<typeof setTimeout> | null = null;
	private skipBusyTimer: ReturnType<typeof setTimeout> | null = null;
	private skipNoticeTimer: ReturnType<typeof setTimeout> | null = null;
	private likeBusyTimer: ReturnType<typeof setTimeout> | null = null;
	private likeRollback: LikeRollback | null = null;
	private pendingSkipPlaybackId: string | null = null;
	private queueSubmitTimers = new Map<string, ReturnType<typeof setTimeout>>();
	private suggestTimer: ReturnType<typeof setTimeout> | null = null;
	private suggestSeq = 0;
	private membershipCheckInFlight = false;
	private searchQueue: Promise<void> = Promise.resolve();
	private searchRestartUsed = false;
	private qualityInFlight = new Set<string>();
	private qualityScheduled = false;
	private anchorPos: number | null = null;
	private anchorAt = 0;
	private anchorRunning = false;
	private pwaHandle: PwaRegistrationHandle | null = null;
	private waitingWorker: ServiceWorker | null = null;
	private disposed = false;

	constructor(i18n: GuestTranslator) {
		this.i18n = i18n;
		this.relay = new GuestRelayController();
		this.search = createSearchController<GuestSearchItem>({
			merge: (existing, incoming) => mergeSearchResults(existing, incoming),
			search: (request) => this.performSearch(request),
			onStateChange: (state) => this.handleSearchState(state)
		});
	}

	get currentPlayback(): PlaybackView | null {
		return this.snapshot?.current_playback ?? null;
	}

	get currentSkip(): SkipView | null {
		const playback = this.currentPlayback;
		const skip = this.snapshot?.skip ?? null;
		if (!playback || !skip) return null;
		return skip.playback_id === playback.playback_id ? skip : null;
	}

	get currentMyVote(): SkipVoteChoice | null {
		const skip = this.currentSkip;
		if (!skip || !skip.open || !this.myVote) return null;
		if (this.myVote.playbackId !== skip.playback_id) return null;
		return this.myVote.choice;
	}

	get hostLabel(): string {
		return this.snapshot?.host_label?.trim() || this.i18n.t('common.host');
	}

	get queueCount(): number {
		return this.snapshot?.pending_proposals?.length ?? 0;
	}

	get partyName(): string {
		return this.snapshot?.party_name?.trim() || this.i18n.t('guest.defaultPartyName');
	}

	get joinPolicy(): 'open' | 'approval_required' | 'closed' {
		return this.snapshot?.join_policy ?? 'open';
	}

	get isJoinClosed(): boolean {
		return this.joinPolicy === 'closed';
	}

	get isJoining(): boolean {
		return this.pendingJoinName != null;
	}

	get screenHref(): string {
		return buildScreenHref(this.inviteHash, this.inviteToken);
	}

	get currentHostBadge(): string | null {
		const playback = this.currentPlayback;
		if (!playback) return null;
		if (playback.participant === 'host') return this.hostLabel;
		const member = this.snapshot?.members.find(
			(entry) => entry.participant === playback.participant
		);
		return member?.is_host ? this.hostLabel : null;
	}

	get currentLiked(): boolean {
		const playback = this.currentPlayback;
		if (!playback || !this.myParticipantId) return false;
		return Array.isArray(playback.liked_by) && playback.liked_by.includes(this.myParticipantId);
	}

	get currentLikeCount(): number {
		return likeCount(this.currentPlayback);
	}

	get skipEligibleForMe(): boolean {
		const skip = this.currentSkip;
		if (!skip) return true;
		if (!this.myParticipantId) return false;
		if (Array.isArray(skip.eligible_participants) && skip.eligible_participants.length > 0) {
			return skip.eligible_participants.includes(this.myParticipantId);
		}
		return this.isMember;
	}

	get currentWaveformPeaks(): number[] {
		const playback = this.currentPlayback;
		const waveform = this.waveform;
		if (!playback || !waveform || !Array.isArray(waveform.peaks) || waveform.peaks.length === 0) {
			return [];
		}
		if (playback.playback_id && waveform.playback_id !== playback.playback_id) return [];
		return waveform.peaks;
	}

	get currentTurnInfo() {
		return deriveTurnInfo({
			participantId: this.myParticipantId,
			proposals: this.snapshot?.pending_proposals ?? [],
			playback: this.currentPlayback,
			currentRound: this.snapshot?.current_round?.number ?? null
		});
	}

	currentPosition(): number | null {
		if (this.anchorPos == null) return null;
		let position = this.anchorPos;
		if (this.anchorRunning) {
			position += Math.max(0, (this.nowMs - this.anchorAt) / 1000);
		}
		const duration = this.playback?.duration_secs;
		if (duration && duration > 0) position = Math.min(position, duration);
		return position;
	}

	currentProgress(): number {
		const duration = this.playback?.duration_secs;
		if (this.playback?.preparing && this.playback.prepare_progress != null) {
			return clamp01(this.playback.prepare_progress);
		}
		const position = this.currentPosition();
		if (position == null || !duration || duration <= 0) return 0;
		return clamp01(position / duration);
	}

	async start(): Promise<void> {
		this.connection = 'connecting';
		this.view = 'setup';
		this.setupTitle = this.i18n.t('guest.join.setupChecking');
		this.setupMessage = this.i18n.t('guest.join.setupCheckingDetail');
		this.setupIsError = false;
		this.inviteHash = typeof location !== 'undefined' ? location.hash || '' : '';
		const token = readInviteTokenFromHash();
		this.inviteToken = token || null;
		const existing = await fetchState();
		if (existing.status === 'ok') {
			await this.restoreSessionIdentity(existing.data, token);
			return;
		}
		if (existing.status === 'error') {
			this.connection = 'offline';
			this.setSetupError(
				i18nKeyUnreachableTitle(this.i18n),
				this.i18n.t('errors.unreachableDetail')
			);
			return;
		}
		if (token) {
			await this.exchangeToken(token);
			return;
		}
		this.connection = 'offline';
		this.setSetupError(
			this.i18n.t('errors.inviteNeededTitle'),
			this.i18n.t('errors.inviteNeededDetail')
		);
	}

	private setSetupError(title: string, message: string): void {
		this.setupTitle = title;
		this.setupMessage = message;
		this.setupIsError = true;
		this.view = 'setup';
	}

	private async restoreSessionIdentity(snapshot: PartySnapshot, token: string): Promise<void> {
		if (token) clearUrlFragment();
		const me = await fetchMe();
		const participant = me.status === 'ok' ? me.participant : loadStoredParticipant();
		this.storeParticipant(participant);
		this.applySnapshot(snapshot);
		this.beginSession();
	}

	private async exchangeToken(token: string): Promise<void> {
		this.setupTitle = this.i18n.t('guest.join.setupChecking');
		this.setupMessage = this.i18n.t('guest.join.setupCheckingDetail');
		this.setupIsError = false;
		this.view = 'setup';
		this.connection = 'connecting';
		this.inviteToken = token;
		try {
			const response = await exchangeInviteToken(token);
			if (!response.ok) {
				this.connection = 'offline';
				if (response.status === 401) {
					this.setSetupError(
						this.i18n.t('errors.inviteInvalidTitle'),
						this.i18n.t('errors.inviteInvalidDetail')
					);
				} else {
					this.setSetupError(
						this.i18n.t('errors.sessionStartFailedTitle'),
						this.i18n.t('errors.sessionStartFailedDetail')
					);
				}
				return;
			}
			clearUrlFragment();
			const me = await fetchMe();
			this.storeParticipant(me.status === 'ok' ? me.participant : null);
			const initial = await fetchState();
			if (initial.status === 'ok') this.applySnapshot(initial.data);
			this.beginSession();
		} catch {
			this.connection = 'offline';
			this.setSetupError(
				this.i18n.t('errors.unreachableTitle'),
				this.i18n.t('errors.unreachableDetail')
			);
		}
	}

	private beginSession(): void {
		this.sessionReady = true;
		this.sessionEnded = false;
		this.connection = 'connecting';
		this.retryAfterMs = 0;
		this.wsRetryMs = RECONNECT_BASE_MS;
		if (this.reconnectTimer) {
			clearTimeout(this.reconnectTimer);
			this.reconnectTimer = null;
		}
		this.refreshView();
		this.startTick();
		this.connectWebSocket();
	}

	private startTick(): void {
		if (this.tickTimer) clearInterval(this.tickTimer);
		this.nowMs = Date.now();
		this.tickTimer = setInterval(() => {
			if (!this.sessionReady || document.hidden) return;
			this.nowMs = Date.now();
		}, 250);
	}

	private refreshView(): void {
		if (!this.sessionReady) return;
		if (this.myParticipantId && this.isMember) {
			this.view = 'home';
		} else if (this.myParticipantId && this.isPending) {
			this.view = 'pending';
		} else {
			this.view = 'join';
		}
	}

	private storeParticipant(id: string | null): void {
		this.myParticipantId = id || null;
		storeParticipantValue(id);
	}

	private updateDocumentTitle(): void {
		if (typeof document === 'undefined') return;
		document.title = this.i18n.t('guest.appTitle', { party: this.partyName });
	}

	// -------------------------------------------------------------------------
	// Snapshot / playback / waveform / presence
	// -------------------------------------------------------------------------

	applySnapshot(data: PartySnapshot): void {
		if (!data) return;
		if (this.myParticipantId) {
			const stillKnown =
				data.members.some((member) => member.participant === this.myParticipantId) ||
				data.pending_joins.some((pending) => pending.participant === this.myParticipantId);
			if (!stillKnown) {
				void this.verifyMembership();
				return;
			}
		}
		this.snapshot = data;
		this.reconcileQueuedTracks(data);
		this.isMember = Boolean(
			this.myParticipantId &&
			data.members.some((member) => member.participant === this.myParticipantId)
		);
		this.isPending = Boolean(
			this.myParticipantId &&
			data.pending_joins.some((pending) => pending.participant === this.myParticipantId)
		);
		this.relay.setMember(this.isMember);
		this.clearLikeBusy(false);
		const currentPlayback = data.current_playback;
		const skip =
			currentPlayback && data.skip && data.skip.playback_id === currentPlayback.playback_id
				? data.skip
				: null;
		if (this.pendingSkipPlaybackId) {
			const samePlayback = Boolean(
				currentPlayback && currentPlayback.playback_id === this.pendingSkipPlaybackId
			);
			if (!samePlayback) {
				this.clearSkipBusy();
			} else if (skip) {
				this.myVote = skip.open ? { playbackId: skip.playback_id, choice: 'yes' } : null;
				this.clearSkipBusy();
			}
		}
		if (this.myVote && (!skip || !skip.open || this.myVote.playbackId !== skip.playback_id)) {
			this.myVote = null;
		}
		this.maybeNotifySkipOpened(currentPlayback, skip);
		this.updateDocumentTitle();
		this.refreshView();
	}

	applySync(data: GuestSyncView): void {
		this.applySnapshot(data.snapshot);
		this.applyPlayback(data.playback);
		this.applyWaveform(data.waveform);
		this.presence = data.presence;
		if (data.invite) {
			// Invite data is kept only as an opaque reference for screen links; QR is not rendered
			// in the guest app (no QR HTML injection surface).
			this.inviteHash = this.inviteHash || '';
		}
		this.relay.applyConfig(data.relay);
	}

	applyPlayback(data: GuestPlaybackView | null): void {
		this.playback = data;
		if (data && typeof data.position_secs === 'number' && Number.isFinite(data.position_secs)) {
			this.anchorPos = data.position_secs;
			this.anchorAt = Date.now();
			this.anchorRunning = Boolean(data.playing && !data.paused);
		} else {
			this.anchorPos = null;
			this.anchorRunning = false;
		}
		this.nowMs = Date.now();
	}

	applyWaveform(data: GuestWaveformView | null): void {
		if (!data) {
			this.waveform = null;
			return;
		}
		const peaks = Array.isArray(data.peaks)
			? data.peaks.filter((value) => typeof value === 'number' && Number.isFinite(value))
			: [];
		const hasPeaks = Boolean(data.playback_id) && peaks.some((value) => value > 0);
		this.waveform = hasPeaks ? { playback_id: data.playback_id, peaks } : null;
	}

	applyPresence(list: GuestPresence[]): void {
		this.presence = Array.isArray(list) ? list : [];
	}

	private async verifyMembership(): Promise<void> {
		if (this.membershipCheckInFlight || !this.myParticipantId) return;
		const expected = this.myParticipantId;
		this.membershipCheckInFlight = true;
		try {
			const [me, fresh] = await Promise.all([fetchMe(), fetchState()]);
			if (this.myParticipantId !== expected) return;
			if (me.status === 'unauthorized' || fresh.status === 'unauthorized') {
				this.stopSession(this.i18n.t('errors.sessionEnded'));
				return;
			}
			if (fresh.status === 'ok') {
				const known =
					fresh.data.members.some((member) => member.participant === expected) ||
					fresh.data.pending_joins.some((pending) => pending.participant === expected);
				if (known) {
					this.applySnapshot(fresh.data);
					return;
				}
				this.revokeMembership();
				return;
			}
			if (fresh.status === 'error') return;
			this.revokeMembership();
		} catch {
			// Keep the current identity on network errors; the next interaction retries.
		} finally {
			this.membershipCheckInFlight = false;
		}
	}

	private revokeMembership(): void {
		const wasInSession = this.sessionReady;
		this.storeParticipant(null);
		this.isMember = false;
		this.isPending = false;
		this.relay.setMember(false);
		this.relay.applyConfig(null);
		this.myVote = null;
		this.clearSkipBusy();
		this.clearLikeBusy(true);
		if (wasInSession) {
			this.toast('info', this.i18n.t('errors.notApproved'));
		}
		this.refreshView();
	}

	// -------------------------------------------------------------------------
	// Connection / WebSocket / polling
	// -------------------------------------------------------------------------

	private connectWebSocket(): void {
		if (!this.sessionReady || this.sessionEnded || this.disposed) return;
		if (
			this.ws &&
			(this.ws.readyState === WebSocket.OPEN || this.ws.readyState === WebSocket.CONNECTING)
		) {
			return;
		}
		const scheme = location.protocol === 'https:' ? 'wss:' : 'ws:';
		let socket: WebSocket;
		try {
			socket = new WebSocket(`${scheme}//${location.host}/ws`);
		} catch {
			this.connection = 'reconnecting';
			this.scheduleReconnect();
			return;
		}
		this.ws = socket;
		socket.onopen = () => {
			if (this.ws !== socket) return;
			this.stopFallbackPolling();
			void this.fetchSync();
			this.flushOutbound();
		};
		socket.onmessage = (event) => {
			if (this.ws !== socket) return;
			const message = parseServerMessage(event.data);
			if (!message) return;
			this.handleServerMessage(message);
			if (message.type === 'sync' && this.ws === socket) this.markConnectionLive();
		};
		socket.onclose = (event) => {
			if (this.ws === socket) {
				this.ws = null;
				this.connection =
					this.sessionReady && !this.sessionEnded ? 'reconnecting' : this.connection;
				if (this.sessionReady && !this.sessionEnded) {
					if (event.code === 4001 || event.code === 4003) {
						this.handleTerminalClose(event.code, event.reason);
						return;
					}
					this.startFallbackPolling();
				}
			} else if (event.code === 4001 || event.code === 4003) {
				if (this.sessionReady && !this.sessionEnded) {
					this.handleTerminalClose(event.code, event.reason);
					return;
				}
			}
			if (this.sessionReady && !this.sessionEnded && !this.ws) this.scheduleReconnect();
		};
		socket.onerror = () => {
			try {
				socket.close();
			} catch {
				// onclose handles reconnection.
			}
		};
	}

	private handleServerMessage(message: ServerMessage): void {
		switch (message.type) {
			case 'sync':
				this.applySync(message.data);
				break;
			case 'snapshot':
				this.applySnapshot(message.data);
				break;
			case 'playback':
				this.applyPlayback(message.data);
				break;
			case 'waveform':
				this.applyWaveform(message.data);
				break;
			case 'presence':
				this.applyPresence(message.data);
				break;
			case 'invite':
				break;
			case 'joined':
				this.storeParticipant(message.participant);
				this.clearJoinWait();
				this.isPending = message.pending;
				break;
			case 'error':
				void this.handleServerError(message.message);
				break;
		}
	}

	private markConnectionLive(): void {
		this.connection = 'live';
		this.wsRetryMs = RECONNECT_BASE_MS;
		this.retryAfterMs = 0;
		if (this.reconnectTimer) {
			clearTimeout(this.reconnectTimer);
			this.reconnectTimer = null;
		}
		this.stopFallbackPolling();
	}

	private nextReconnectDelay(): number {
		const base = Math.min(this.wsRetryMs, RECONNECT_MAX_MS);
		const jittered = Math.round(base * (0.5 + Math.random() * 0.5));
		this.wsRetryMs = Math.min(this.wsRetryMs * 2, RECONNECT_MAX_MS);
		return Math.max(250, jittered);
	}

	private scheduleReconnect(overrideDelayMs?: number): void {
		if (!this.sessionReady || this.sessionEnded || this.disposed) return;
		const hasOverride = typeof overrideDelayMs === 'number' && overrideDelayMs > 0;
		if (this.reconnectTimer) {
			if (!hasOverride) return;
			clearTimeout(this.reconnectTimer);
			this.reconnectTimer = null;
		}
		if (hasOverride) this.retryAfterMs = overrideDelayMs;
		const delay = this.retryAfterMs > 0 ? this.retryAfterMs : this.nextReconnectDelay();
		this.retryAfterMs = 0;
		this.reconnectTimer = setTimeout(
			() => {
				this.reconnectTimer = null;
				this.connectWebSocket();
			},
			Math.max(0, delay)
		);
	}

	retryNow(): void {
		if (!this.sessionReady || this.sessionEnded) return;
		if (this.reconnectTimer) {
			clearTimeout(this.reconnectTimer);
			this.reconnectTimer = null;
		}
		this.wsRetryMs = RECONNECT_BASE_MS;
		this.retryAfterMs = 0;
		if (
			!this.ws ||
			this.ws.readyState === WebSocket.CLOSED ||
			this.ws.readyState === WebSocket.CLOSING
		) {
			this.connectWebSocket();
		}
		if (!this.ws || this.ws.readyState !== WebSocket.OPEN) {
			void this.fetchSync();
		}
	}

	private startFallbackPolling(): void {
		if (this.fallbackTimer || !this.sessionReady) return;
		this.fallbackTimer = setInterval(() => {
			if (!this.sessionReady || document.hidden) return;
			void this.fetchSync();
		}, FALLBACK_POLL_MS);
	}

	private stopFallbackPolling(): void {
		if (this.fallbackTimer) {
			clearInterval(this.fallbackTimer);
			this.fallbackTimer = null;
		}
	}

	private async fetchSync(): Promise<void> {
		if (!this.sessionReady || this.fallbackBusy) return;
		this.fallbackBusy = true;
		try {
			const result = await fetchSync();
			if (!this.sessionReady) return;
			if (result.status === 'unauthorized') {
				this.stopSession(this.i18n.t('errors.sessionEnded'));
				return;
			}
			if (result.status === 'rate_limited') {
				if (result.retryAfterMs && result.retryAfterMs > 0)
					this.scheduleReconnect(result.retryAfterMs);
				return;
			}
			if (result.status === 'ok') this.applySync(result.data);
		} finally {
			this.fallbackBusy = false;
		}
	}

	async fetchPresenceIfNeeded(): Promise<void> {
		if (!this.sessionReady) return;
		if (this.ws && this.ws.readyState === WebSocket.OPEN) return;
		const result = await fetchPresence();
		if (result.status === 'unauthorized') {
			this.stopSession(this.i18n.t('errors.sessionEnded'));
			return;
		}
		if (result.status === 'ok') this.applyPresence(result.data);
	}

	async refreshPlayback(): Promise<void> {
		if (!this.sessionReady) return;
		const result = await fetchPlayback();
		if (result.status === 'unauthorized') {
			this.stopSession(this.i18n.t('errors.sessionEnded'));
			return;
		}
		if (result.status === 'ok') this.applyPlayback(result.data);
	}

	// -------------------------------------------------------------------------
	// Outbound messaging / errors
	// -------------------------------------------------------------------------

	private sendMessage(payload: WsPayload): boolean {
		if (!this.sessionReady) {
			this.toast('error', this.i18n.t('common.notConnected'));
			return false;
		}
		if (this.ws && this.ws.readyState === WebSocket.OPEN) {
			try {
				this.ws.send(JSON.stringify(payload));
				return true;
			} catch {
				try {
					this.ws.close();
				} catch {
					// Reconnect handles it.
				}
			}
		}
		if (payload.type !== 'join' && payload.type !== 'submit_proposal') {
			this.toast('error', this.i18n.t('common.notConnected'));
			return false;
		}
		if (this.outbound.length >= MAX_OUTBOUND) {
			this.toast('error', this.i18n.t('errors.sendFailed'));
			return false;
		}
		this.outbound.push(payload);
		if (
			!this.ws ||
			this.ws.readyState === WebSocket.CLOSED ||
			this.ws.readyState === WebSocket.CLOSING
		) {
			this.connectWebSocket();
		}
		return true;
	}

	private flushOutbound(): void {
		if (!this.ws || this.ws.readyState !== WebSocket.OPEN || this.outbound.length === 0) return;
		const pending = this.outbound.splice(0, this.outbound.length);
		for (let index = 0; index < pending.length; index += 1) {
			try {
				this.ws.send(JSON.stringify(pending[index]));
			} catch {
				this.outbound = pending.slice(index).concat(this.outbound);
				return;
			}
		}
	}

	private friendlyServerError(message: string): string {
		const text = String(message || '').trim();
		const lower = text.toLowerCase();
		if (!text) return this.i18n.t('errors.serverGeneric');
		if (lower.includes('skip vote is already closed') || lower.includes('skip motion is closed'))
			return text;
		if (lower.includes('already voted')) return this.i18n.t('errors.alreadyVoted');
		if (lower.includes('already joined')) return this.i18n.t('errors.alreadyJoined');
		if (
			lower.includes('display name is already in use') ||
			lower.includes('display name is taken') ||
			lower.includes('name is already')
		) {
			return this.i18n.t('errors.nameInUse');
		}
		if (lower.includes('not eligible')) return this.i18n.t('errors.notEligible');
		if (lower.includes('not joined')) return this.i18n.t('errors.notJoined');
		if (lower.includes('pending approval')) return this.i18n.t('errors.pendingApproval');
		if (lower.includes('not an approved member')) return this.i18n.t('errors.notApproved');
		if (lower.includes('no track is playing') || lower.includes('no track is currently playing')) {
			return this.i18n.t('errors.nothingPlaying');
		}
		if (lower.includes('guest list') && lower.includes('closed'))
			return this.i18n.t('errors.guestListClosed');
		if (lower.includes('title is required')) return this.i18n.t('errors.titleRequired');
		if (lower.includes('characters') || lower.includes('too long'))
			return this.i18n.t('errors.tooLong');
		return text;
	}

	private async handleServerError(message: string): Promise<void> {
		const lower = message.toLowerCase();
		if (
			lower.includes('display name is already in use') ||
			lower.includes('display name is taken') ||
			lower.includes('name is already')
		) {
			const recovered = await this.recoverIdentityFromServer();
			if (recovered) return;
			this.clearJoinWait();
			this.toast('error', this.i18n.t('errors.nameInUse'));
			return;
		}
		this.clearJoinWait();
		this.outbound = [];
		this.clearPendingQueueSubmissions();
		this.clearSkipBusy();
		this.clearLikeBusy(true);
		if (this.myVote) this.myVote = null;
		this.toast('error', this.friendlyServerError(message));
	}

	// -------------------------------------------------------------------------
	// Join / leave / terminal states
	// -------------------------------------------------------------------------

	async joinParty(name: string): Promise<void> {
		if (this.pendingJoinName) return;
		if (this.isJoinClosed) {
			this.toast('error', this.i18n.t('errors.guestListClosed'));
			return;
		}
		const clean = name.trim();
		if (!clean) {
			this.toast('error', this.i18n.t('errors.nameEmpty'));
			return;
		}
		storeNicknameValue(clean);
		this.nickname = clean;
		this.pendingJoinName = clean;
		this.joinAttempts = 1;
		if (!this.sendMessage({ type: 'join', display_name: clean })) {
			this.pendingJoinName = null;
			return;
		}
		this.armJoinTimer(clean);
	}

	private armJoinTimer(name: string): void {
		if (this.joinTimer) clearTimeout(this.joinTimer);
		this.joinTimer = setTimeout(() => {
			this.joinTimer = null;
			if (this.pendingJoinName !== name) return;
			void this.recoverIdentityFromServer().then((recovered) => {
				if (recovered || this.pendingJoinName !== name) return;
				if (this.joinAttempts < 2) {
					this.joinAttempts += 1;
					this.sendMessage({ type: 'join', display_name: name });
					this.armJoinTimer(name);
					return;
				}
				this.clearJoinWait();
				this.toast('error', this.i18n.t('errors.joinFailed'));
			});
		}, 8000);
	}

	private clearJoinWait(): void {
		this.pendingJoinName = null;
		this.joinAttempts = 0;
		if (this.joinTimer) {
			clearTimeout(this.joinTimer);
			this.joinTimer = null;
		}
	}

	private async recoverIdentityFromServer(): Promise<boolean> {
		const me = await fetchMe();
		if (me.status === 'ok' && me.participant) {
			this.storeParticipant(me.participant);
			this.clearJoinWait();
			const result = await fetchState();
			if (result.status === 'ok') this.applySnapshot(result.data);
			return true;
		}
		return false;
	}

	async confirmLeave(): Promise<void> {
		if (!this.sessionReady || this.sessionEnded) return;
		const sent = this.sendMessage({ type: 'leave_party' });
		if (!sent) return;
		this.stopTerminalSession(this.i18n.t('errors.leftTitle'), this.i18n.t('errors.leftDetail'));
	}

	stopSession(message: string): void {
		this.stopTerminalSession(
			this.i18n.t('errors.sessionEndedTitle'),
			message || this.i18n.t('errors.sessionEnded')
		);
	}

	private stopTerminalSession(title: string, message: string): void {
		if (this.sessionEnded) return;
		this.sessionEnded = true;
		this.sessionReady = false;
		this.connection = 'offline';
		this.stopFallbackPolling();
		if (this.tickTimer) {
			clearInterval(this.tickTimer);
			this.tickTimer = null;
		}
		if (this.reconnectTimer) {
			clearTimeout(this.reconnectTimer);
			this.reconnectTimer = null;
		}
		if (this.ws) {
			const socket = this.ws;
			this.ws = null;
			try {
				socket.close();
			} catch {
				// Ignore close errors.
			}
		}
		this.clearLocalSession();
		this.setSetupError(title, message);
	}

	private handleTerminalClose(code: number, reason: string): void {
		if (code === 4001) {
			this.stopTerminalSession(
				this.i18n.t('errors.partyStoppedTitle'),
				this.i18n.t('errors.partyStopped')
			);
			return;
		}
		if (reason === 'left') {
			this.stopTerminalSession(this.i18n.t('errors.leftTitle'), this.i18n.t('errors.leftDetail'));
			return;
		}
		if (reason === 'removed') {
			this.stopTerminalSession(
				this.i18n.t('errors.removedTitle'),
				this.i18n.t('errors.removedDetail')
			);
			return;
		}
		this.stopTerminalSession(
			this.i18n.t('errors.sessionEndedTitle'),
			this.i18n.t('errors.sessionEndedDetail')
		);
	}

	private clearLocalSession(): void {
		this.storeParticipant(null);
		this.isMember = false;
		this.isPending = false;
		this.relay.setMember(false);
		this.relay.applyConfig(null);
		this.myVote = null;
		this.searchInput = '';
		this.search.reset();
		this.searchNotice = null;
		this.artistFilter = null;
		this.artistFilterProvider = null;
		this.suggestions = [];
		this.suggestionsOpen = false;
		this.suggestActive = -1;
		this.clearPendingQueueSubmissions();
		this.qualityInFlight.clear();
		this.qualityCache = {};
		this.qualityPending = {};
		this.hideSkipNotice();
		storeSkipNoticeValue('');
		this.connection = 'offline';
		this.outbound = [];
		this.clearJoinWait();
		this.clearSkipBusy();
		this.clearLikeBusy(false);
		this.presence = [];
		this.snapshot = null;
		this.playback = null;
		this.waveform = null;
		this.inviteToken = null;
		this.inviteHash = '';
		this.queuedTracks = {};
		this.anchorPos = null;
		this.anchorRunning = false;
		this.nowMs = Date.now();
	}

	// -------------------------------------------------------------------------
	// Likes (optimistic)
	// -------------------------------------------------------------------------

	private clearLikeBusy(restore: boolean): void {
		this.likeBusy = false;
		if (this.likeBusyTimer) {
			clearTimeout(this.likeBusyTimer);
			this.likeBusyTimer = null;
		}
		const rollback = this.likeRollback;
		this.likeRollback = null;
		if (
			restore &&
			rollback &&
			this.snapshot?.current_playback &&
			this.snapshot.current_playback.playback_id === rollback.playbackId
		) {
			const current = this.snapshot.current_playback;
			if (current) {
				this.snapshot = {
					...this.snapshot,
					current_playback: rollbackOptimisticLike(current, rollback.previous)
				};
			}
		}
	}

	toggleLike(): void {
		if (this.likeBusy) return;
		const playback = this.currentPlayback;
		if (!playback) {
			this.toast('error', this.i18n.t('errors.nothingPlaying'));
			return;
		}
		if (!this.isMember) {
			this.toast(
				'error',
				this.i18n.t(this.isPending ? 'errors.pendingApproval' : 'errors.notMemberLike')
			);
			return;
		}
		if (!this.sendMessage({ type: 'toggle_like' })) return;
		tapFeedback(12);
		const result = optimisticLike(playback, this.myParticipantId);
		this.likeRollback = {
			playbackId: playback.playback_id,
			previous: result.previous
		};
		this.snapshot = { ...this.snapshot!, current_playback: result.playback };
		this.likeBusy = true;
		if (this.likeBusyTimer) clearTimeout(this.likeBusyTimer);
		this.likeBusyTimer = setTimeout(() => {
			this.likeBusyTimer = null;
			if (this.likeBusy) {
				this.clearLikeBusy(true);
				this.toast('error', this.i18n.t('errors.likeTimeout'));
			}
		}, LIKE_TIMEOUT_MS);
	}

	// -------------------------------------------------------------------------
	// Skip voting + one-shot skip notice
	// -------------------------------------------------------------------------

	private clearSkipBusy(): void {
		this.skipBusy = false;
		this.pendingSkipPlaybackId = null;
		if (this.skipBusyTimer) {
			clearTimeout(this.skipBusyTimer);
			this.skipBusyTimer = null;
		}
	}

	private skipRequesterName(skip: SkipView): string {
		if (skip.requested_by_name?.trim()) return skip.requested_by_name.trim();
		if (skip.requested_by) {
			const member = this.snapshot?.members.find(
				(entry) => entry.participant === skip.requested_by
			);
			if (member?.display_name) return member.display_name;
		}
		return this.i18n.t('skip.requesterUnknown');
	}

	private hideSkipNotice(): void {
		if (this.skipNoticeTimer) {
			clearTimeout(this.skipNoticeTimer);
			this.skipNoticeTimer = null;
		}
		this.skipNotice = null;
	}

	private maybeNotifySkipOpened(playback: PlaybackView | null, skip: SkipView | null): void {
		const openSkip =
			playback && skip && skip.open && skip.playback_id === playback.playback_id ? skip : null;
		if (!openSkip) {
			storeSkipNoticeValue('');
			this.hideSkipNotice();
			return;
		}
		const key = skipNoticeKey(openSkip.playback_id, this.myParticipantId, openSkip.requested_by);
		if (!this.skipNotice || this.skipNotice.key !== key) {
			const stored = loadStoredSkipNotice();
			storeSkipNoticeValue(key);
			if (!shouldShowSkipNotice(stored, key)) {
				this.hideSkipNotice();
				return;
			}
			this.skipNotice = { key, requesterName: this.skipRequesterName(openSkip) };
			if (this.skipNoticeTimer) clearTimeout(this.skipNoticeTimer);
			this.skipNoticeTimer = setTimeout(() => {
				this.skipNoticeTimer = null;
				this.skipNotice = null;
			}, SKIP_NOTICE_TIMEOUT_MS);
		}
	}

	requestSkip(): void {
		if (!this.isMember) {
			this.toast('error', this.i18n.t('errors.notMemberVote'));
			return;
		}
		const playback = this.currentPlayback;
		if (!playback) {
			this.toast('error', this.i18n.t('errors.nothingPlaying'));
			return;
		}
		if (this.skipBusy || this.pendingSkipPlaybackId) return;
		const vote = this.currentMyVote;
		if (vote === 'yes') return;
		if (vote === 'no') {
			this.toast('error', this.i18n.t('errors.alreadyVotedNo'));
			return;
		}
		const skip = this.currentSkip;
		if (skip && !skip.open) {
			this.toast('error', this.i18n.t('errors.skipClosed'));
			return;
		}
		if (skip && !this.skipEligibleForMe) {
			this.toast('error', this.i18n.t('errors.notEligible'));
			return;
		}
		if (!this.sendMessage({ type: 'request_skip' })) return;
		tapFeedback(18);
		this.skipBusy = true;
		this.pendingSkipPlaybackId = playback.playback_id;
		if (this.skipBusyTimer) clearTimeout(this.skipBusyTimer);
		this.skipBusyTimer = setTimeout(() => {
			this.skipBusyTimer = null;
			if (this.pendingSkipPlaybackId) {
				this.clearSkipBusy();
				this.toast('error', this.i18n.t('errors.skipTimeout'));
			}
		}, SKIP_TIMEOUT_MS);
	}

	castVote(choice: SkipVoteChoice): void {
		const playback = this.currentPlayback;
		const skip = this.currentSkip;
		if (!playback || !skip || !skip.open) return;
		if (!this.isMember) {
			this.toast('error', this.i18n.t('errors.memberVoteOnly'));
			return;
		}
		if (this.skipBusy || this.pendingSkipPlaybackId || this.currentMyVote) return;
		if (!this.sendMessage({ type: 'vote', choice })) return;
		tapFeedback(12);
		this.myVote = { playbackId: skip.playback_id, choice };
		this.hideSkipNotice();
	}

	voteFromNotice(choice: SkipVoteChoice): void {
		this.castVote(choice);
		this.hideSkipNotice();
	}

	dismissSkipNotice(): void {
		this.hideSkipNotice();
	}

	connectionLabelKey(): MessageKey {
		switch (this.connection) {
			case 'live':
				return 'guest.header.connectionLive';
			case 'reconnecting':
				return 'guest.header.connectionReconnecting';
			case 'offline':
				return 'guest.header.connectionOffline';
			case 'ended':
				return 'guest.header.connectionEnded';
			default:
				return 'guest.header.connectionConnecting';
		}
	}

	// -------------------------------------------------------------------------
	// Queue submission (anti-double queue)
	// -------------------------------------------------------------------------

	private reconcileQueuedTracks(data: PartySnapshot): void {
		const statuses = authoritativeQueuedStatuses(data);
		this.queuedTracks = { ...statuses };
		for (const key of Object.keys(this.submittingKeys)) {
			if (statuses[key]) {
				const next = { ...this.submittingKeys };
				delete next[key];
				this.submittingKeys = next;
				const timer = this.queueSubmitTimers.get(key);
				if (timer) clearTimeout(timer);
				this.queueSubmitTimers.delete(key);
			}
		}
	}

	private markQueueSubmitting(key: string): void {
		this.submittingKeys = { ...this.submittingKeys, [key]: true };
		const existing = this.queueSubmitTimers.get(key);
		if (existing) clearTimeout(existing);
		const timer = setTimeout(() => {
			this.queueSubmitTimers.delete(key);
			if (!this.submittingKeys[key]) return;
			const next = { ...this.submittingKeys };
			delete next[key];
			this.submittingKeys = next;
			this.toast('error', this.i18n.t('queue.submitTimeout'));
		}, QUEUE_SUBMIT_TIMEOUT_MS);
		this.queueSubmitTimers.set(key, timer);
	}

	private clearPendingQueueSubmissions(): void {
		for (const timer of this.queueSubmitTimers.values()) clearTimeout(timer);
		this.queueSubmitTimers.clear();
		this.submittingKeys = {};
	}

	queueStateFor(
		item: GuestSearchItem
	): 'idle' | 'submitting' | 'queued' | 'playing' | 'unavailable' | 'local' {
		if (item.provider !== 'youtube' && item.provider !== 'soundcloud') {
			return item.local || item.provider === 'local' || item.origin === 'folder'
				? 'local'
				: 'unavailable';
		}
		const key = `${item.provider}:${item.source_id}`;
		const authoritative = this.queuedTracks[key];
		if (authoritative === 'playing' || authoritative === 'queued') return authoritative;
		if (this.submittingKeys[key]) return 'submitting';
		return 'idle';
	}

	async queueItem(item: GuestSearchItem): Promise<void> {
		if (item.provider !== 'youtube' && item.provider !== 'soundcloud') {
			this.toast('error', this.i18n.t('errors.queueOnlyProviders'));
			return;
		}
		if (!this.isMember) {
			this.toast('error', this.i18n.t('errors.notMemberQueue'));
			return;
		}
		const title = truncateProposalTitle(item.title);
		if (!title) {
			this.toast('error', this.i18n.t('errors.noTitle'));
			return;
		}
		const key = `${item.provider}:${item.source_id}`;
		if (this.submittingKeys[key] || this.queuedTracks[key]) return;
		const authoritative = authoritativeQueuedStatuses(this.snapshot);
		if (authoritative[key]) {
			this.queuedTracks = { ...authoritative };
			return;
		}
		const artist = cleanArtistName(item.artist);
		const payload: WsPayload = {
			type: 'submit_proposal',
			title,
			source_id: item.source_id,
			provider: item.provider
		};
		if (artist) payload.artist = artist;
		if (this.sendMessage(payload)) {
			tapFeedback(10);
			this.markQueueSubmitting(key);
		}
	}

	// -------------------------------------------------------------------------
	// Search controller, suggestions, filters and quality labels
	// -------------------------------------------------------------------------

	private enqueueSearch<T>(work: () => Promise<T>): Promise<T> {
		const run = this.searchQueue.then(work, work);
		this.searchQueue = run.then(
			() => undefined,
			() => undefined
		);
		return run;
	}

	private async performSearch(request: {
		query: string;
		artist: string | null;
		cursor: string | null;
		signal: AbortSignal;
	}) {
		if (request.signal.aborted) throw abortedError();
		const payload = {
			query: request.query,
			artist: request.artist,
			cursor: request.cursor
		};
		try {
			const response = await this.enqueueSearch(async () => {
				if (request.signal.aborted) throw abortedError();
				return searchGuest(payload, request.signal);
			});
			if (response.duration_filter) {
				this.durationFilterEnabled = response.duration_filter.enabled;
				this.durationFilterMinutes = Math.max(
					1,
					Math.min(MAX_DURATION_MINUTES, Math.round(response.duration_filter.minutes))
				);
			}
			return {
				results: response.results,
				nextCursor: response.next_cursor,
				artistFilter: response.artist_filter
			};
		} catch (error) {
			if (error instanceof GuestApiError) {
				if (error.unauthorized) {
					this.stopSession(this.i18n.t('errors.sessionEnded'));
					throw error;
				}
				if (error.cursorExpired) {
					throw new GuestApiError(this.i18n.t('errors.cursorExpired'), {
						status: 409,
						code: 'cursor_expired'
					});
				}
				if (error.status === 429) {
					throw new GuestApiError(
						this.i18n.t(request.cursor ? 'guest.search.busyAppend' : 'guest.search.busyInitial'),
						{ status: 429 }
					);
				}
				if (error.code === 'invalid_artist') {
					throw new GuestApiError(this.i18n.t('errors.invalidArtist'), {
						status: error.status,
						code: error.code
					});
				}
				throw new GuestApiError(
					this.i18n.t(request.cursor ? 'guest.search.loadMoreFailed' : 'errors.searchFailed'),
					{ status: error.status, code: error.code }
				);
			}
			if (error instanceof Error && error.name === 'AbortError') throw error;
			throw new Error(
				this.i18n.t(request.cursor ? 'guest.search.loadMoreFailed' : 'errors.network')
			);
		}
	}

	private handleSearchState(state: SearchState<GuestSearchItem>): void {
		this.searchState = state;
		if (
			state.cursorExpired &&
			state.errorScope === 'more' &&
			!this.searchRestartUsed &&
			state.query
		) {
			this.searchRestartUsed = true;
			this.searchNotice = this.i18n.t('guest.search.resultsRefreshed');
			queueMicrotask(() => {
				if (this.sessionReady && !this.sessionEnded) {
					void this.search.submit(state.query, state.artist);
				}
			});
			return;
		}
		if (state.status === 'ready' && state.items.length > 0) {
			this.scheduleQualityFetch();
		}
	}

	async resolveUrl(url: string): Promise<void> {
		if (this.urlResolving || !this.sessionReady) return;
		const clean = url.trim();
		if (!clean) return;
		this.urlResolving = true;
		this.urlError = null;
		try {
			const item = await this.enqueueSearch(() => resolveGuestUrl(clean));
			if (!item || !item.provider || !item.source_id) {
				throw new Error(this.i18n.t('errors.searchFailed'));
			}
			this.searchSeqBump();
			if (this.suggestTimer) {
				clearTimeout(this.suggestTimer);
				this.suggestTimer = null;
			}
			this.suggestions = [];
			this.suggestionsOpen = false;
			this.suggestActive = -1;
			this.searchNotice = null;
			this.artistFilter = null;
			this.artistFilterProvider = null;
			this.searchInput = clean;
			this.search.dispatch({ type: 'submit', query: clean });
			const generation = this.search.getState().generation;
			this.search.dispatch({
				type: 'pageLoaded',
				generation,
				results: [item],
				nextCursor: null,
				append: false
			});
		} catch (error) {
			if (error instanceof GuestApiError && error.unauthorized) {
				this.stopSession(this.i18n.t('errors.sessionEnded'));
				return;
			}
			this.urlError =
				error instanceof Error && error.message
					? error.message
					: this.i18n.t('errors.searchFailed');
		} finally {
			this.urlResolving = false;
		}
	}

	submitSearch(query: string, artist: string | null = null): void {
		const clean = query.trim();
		if (!clean) {
			if (this.artistFilter) {
				this.artistFilter = null;
				this.artistFilterProvider = null;
			}
			this.toast('error', this.i18n.t('guest.search.emptyQuery'));
			return;
		}
		if (Array.from(clean).length > 200) {
			this.toast('error', this.i18n.t('guest.search.queryTooLong'));
			return;
		}
		this.searchInput = clean;
		this.searchRestartUsed = false;
		this.searchNotice = null;
		this.clearSuggestions();
		void this.search.submit(clean, artist ?? this.artistFilter);
	}

	loadMoreSearch(): void {
		void this.search.loadMore();
	}

	retrySearch(): void {
		const state = this.searchState;
		if (state.cursorExpired && state.query) {
			this.searchRestartUsed = false;
			void this.search.submit(state.query, state.artist);
			return;
		}
		void this.search.retry();
	}

	resetSearch(): void {
		this.searchSeqBump();
		this.search.reset();
		this.searchState = createInitialSearchState<GuestSearchItem>();
		this.searchNotice = null;
		this.urlError = null;
		this.urlResolving = false;
		this.searchInput = '';
		this.artistFilter = null;
		this.artistFilterProvider = null;
		this.clearSuggestions();
	}

	private searchSeqBump(): void {
		this.suggestSeq += 1;
		if (this.suggestTimer) {
			clearTimeout(this.suggestTimer);
			this.suggestTimer = null;
		}
	}

	handleSearchInput(value: string): void {
		this.searchInput = value;
		this.urlError = null;
		if (!value.trim()) {
			if (this.artistFilter) {
				this.artistFilter = null;
				this.artistFilterProvider = null;
			}
			if (this.searchState.query) this.resetSearch();
			this.clearSuggestions();
			return;
		}
		this.scheduleSuggestions(value.trim());
	}

	private clearSuggestions(): void {
		this.searchSeqBump();
		this.suggestions = [];
		this.suggestionsOpen = false;
		this.suggestActive = -1;
	}

	private scheduleSuggestions(query: string): void {
		if (this.suggestTimer) clearTimeout(this.suggestTimer);
		this.suggestTimer = null;
		if (!query || query.length < 2 || !this.sessionReady || this.searchState.status === 'loading') {
			this.clearSuggestions();
			return;
		}
		const seq = ++this.suggestSeq;
		this.suggestTimer = setTimeout(() => {
			this.suggestTimer = null;
			void this.fetchSuggestions(query, seq);
		}, 180);
	}

	private async fetchSuggestions(query: string, seq: number): Promise<void> {
		try {
			const raw = await this.enqueueSearch(() => suggestGuest(query));
			if (seq !== this.suggestSeq || !this.sessionReady) return;
			if (this.searchInput.trim() !== query.trim()) return;
			const parsed = parseSuggestions(raw);
			this.suggestions = parsed;
			this.suggestActive = -1;
			this.suggestionsOpen = parsed.length > 0;
		} catch (error) {
			if (error instanceof GuestApiError && error.unauthorized) {
				this.stopSession(this.i18n.t('errors.sessionEnded'));
				return;
			}
			if (seq === this.suggestSeq) {
				this.suggestions = [];
				this.suggestionsOpen = false;
			}
		}
	}

	chooseSuggestion(suggestion: GuestSuggestion): void {
		this.clearSuggestions();
		if (suggestion.kind === 'artist') {
			this.openArtist(suggestion.artist ?? suggestion.text, suggestion.provider ?? null);
			return;
		}
		this.searchInput = suggestion.text;
		this.submitSearch(suggestion.text);
	}

	openArtist(artist: string, provider: string | null = null): void {
		const clean = cleanArtistName(artist);
		if (!clean) return;
		this.artistFilter = clean;
		this.artistFilterProvider = provider;
		this.searchInput = clean;
		this.submitSearch(clean, clean);
	}

	clearArtistFilter(rerun = true): void {
		if (!this.artistFilter) return;
		this.artistFilter = null;
		this.artistFilterProvider = null;
		if (rerun && (this.searchState.query || this.searchInput.trim())) {
			this.submitSearch(this.searchState.query || this.searchInput.trim(), null);
		}
	}

	setProviderFilter(filter: 'all' | 'youtube' | 'soundcloud'): void {
		this.providerFilter = filter;
	}

	private scheduleQualityFetch(): void {
		if (this.qualityScheduled) return;
		this.qualityScheduled = true;
		queueMicrotask(() => {
			this.qualityScheduled = false;
			const items = this.searchState.items;
			const missing = items.filter((item) => {
				if (item.provider !== 'youtube' && item.provider !== 'soundcloud') return false;
				const key = `${item.provider}:${item.source_id}`;
				return !this.qualityCache[key] && !this.qualityInFlight.has(key) && !item.quality;
			});
			if (missing.length === 0) return;
			void this.fetchQualityBatch(missing.slice(0, 20));
		});
	}

	private async fetchQualityBatch(items: GuestSearchItem[]): Promise<void> {
		if (!this.sessionReady) return;
		const keys = items.map((item) => `${item.provider}:${item.source_id}`);
		const pending = { ...this.qualityPending };
		for (const key of keys) {
			this.qualityInFlight.add(key);
			pending[key] = true;
		}
		this.qualityPending = pending;
		try {
			const response = await qualityGuest(
				items.map((item) => ({ provider: item.provider, source_id: item.source_id }))
			);
			for (const result of response.results) {
				const key = `${result.provider}:${result.source_id}`;
				this.qualityCache = { ...this.qualityCache, [key]: result };
			}
		} catch (error) {
			if (error instanceof GuestApiError && error.unauthorized) {
				this.stopSession(this.i18n.t('errors.sessionEnded'));
			}
			// Quality labels are best-effort; ignore transient failures.
		} finally {
			const nextPending = { ...this.qualityPending };
			for (const key of keys) {
				this.qualityInFlight.delete(key);
				delete nextPending[key];
			}
			this.qualityPending = nextPending;
		}
	}

	qualityFor(item: GuestSearchItem): QualityInfoLike | null {
		const key = `${item.provider}:${item.source_id}`;
		const cached = this.qualityCache[key];
		const candidates: Array<QualityInfoLike | null | undefined> = [];
		if (cached?.status === 'resolved' && cached.quality) candidates.push(cached.quality);
		candidates.push(item.quality);
		for (const source of item.sources ?? []) candidates.push(source.quality);
		return bestQualityFromList(candidates);
	}

	qualityLabelFor(item: GuestSearchItem): string {
		return qualityLabel(this.qualityFor(item));
	}

	qualityLoadingFor(item: GuestSearchItem): boolean {
		const key = `${item.provider}:${item.source_id}`;
		return Boolean(this.qualityPending[key]);
	}

	// -------------------------------------------------------------------------
	// PWA update prompt
	// -------------------------------------------------------------------------

	initPwa(): void {
		if (this.pwaHandle) return;
		this.pwaHandle = registerGuestServiceWorker({
			onUpdate: (worker) => {
				this.waitingWorker = worker;
				this.updateAvailable = true;
			}
		});
	}

	applyUpdate(): void {
		this.updateAvailable = false;
		if (this.waitingWorker) {
			this.pwaHandle?.update(this.waitingWorker);
			this.waitingWorker = null;
		}
	}

	dismissUpdate(): void {
		this.updateAvailable = false;
	}

	// -------------------------------------------------------------------------
	// Notifications / lifecycle
	// -------------------------------------------------------------------------

	toast(tone: ToastTone, title: string, detail?: string): void {
		this.toasts.push(tone, title, detail);
	}

	attachWindowListeners(): () => void {
		if (typeof window === 'undefined') return () => {};
		const onVisibility = () => {
			if (!document.hidden && this.sessionReady) {
				if (!this.ws || this.ws.readyState !== WebSocket.OPEN) this.retryNow();
				this.nowMs = Date.now();
			}
		};
		const onOnline = () => {
			if (this.sessionReady) this.retryNow();
		};
		const onOffline = () => {
			if (this.sessionReady && !this.sessionEnded) {
				this.connection = 'reconnecting';
			}
		};
		document.addEventListener('visibilitychange', onVisibility);
		window.addEventListener('online', onOnline);
		window.addEventListener('offline', onOffline);
		return () => {
			document.removeEventListener('visibilitychange', onVisibility);
			window.removeEventListener('online', onOnline);
			window.removeEventListener('offline', onOffline);
		};
	}

	dispose(): void {
		this.disposed = true;
		this.sessionEnded = true;
		this.sessionReady = false;
		this.stopFallbackPolling();
		if (this.tickTimer) clearInterval(this.tickTimer);
		if (this.reconnectTimer) clearTimeout(this.reconnectTimer);
		if (this.joinTimer) clearTimeout(this.joinTimer);
		if (this.skipBusyTimer) clearTimeout(this.skipBusyTimer);
		if (this.skipNoticeTimer) clearTimeout(this.skipNoticeTimer);
		if (this.likeBusyTimer) clearTimeout(this.likeBusyTimer);
		if (this.suggestTimer) clearTimeout(this.suggestTimer);
		this.clearPendingQueueSubmissions();
		this.search.cancel();
		if (this.ws) {
			try {
				this.ws.close();
			} catch {
				// Ignore.
			}
			this.ws = null;
		}
		this.relay.dispose();
		this.pwaHandle?.dispose();
		this.pwaHandle = null;
	}
}

function i18nKeyUnreachableTitle(i18n: GuestTranslator): string {
	return i18n.t('errors.unreachableTitle');
}

export function createGuestController(i18n: GuestTranslator): GuestController {
	return new GuestController(i18n);
}

export function pendingProposalTitle(proposal: PendingProposalView): string {
	return truncate(proposal.title || 'Untitled', 120);
}

export const SKIP_NOTICE_KEY = SKIP_NOTICE_STORAGE_KEY;
