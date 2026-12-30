import {
	parseServerMessage,
	type GuestInviteView,
	type GuestLyrics,
	type GuestPlaybackView,
	type GuestPresence,
	type GuestSyncView,
	type GuestWaveformView,
	type MessageKey,
	type MessageParams,
	type PartySnapshot,
	type ServerMessage
} from '@party-player/shared';
import { exchangeInviteToken, fetchState, fetchSync, parseRetryAfterMs } from './api';
import { fetchLyricsCurrent } from './lyrics-api';
import { clearUrlFragment, readInviteTokenFromHash } from './browser';
import type { GuestTranslator } from './guest-state.svelte';
import { registerGuestServiceWorker, type PwaRegistrationHandle } from './pwa';

export type ScreenConnectionState = 'connecting' | 'live' | 'reconnecting';
export type ScreenLyricsStatus =
	'idle' | 'loading' | 'synced' | 'plain' | 'instrumental' | 'not_found' | 'error';

const RECONNECT_BASE_MS = 1000;
const RECONNECT_MAX_MS = 20000;
const FALLBACK_POLL_MS = 5000;
const LYRICS_RETRY_MS = 5000;

export class ScreenController {
	readonly i18n: GuestTranslator;
	connection = $state<ScreenConnectionState>('connecting');
	snapshot = $state<PartySnapshot | null>(null);
	playback = $state<GuestPlaybackView | null>(null);
	waveform = $state<GuestWaveformView | null>(null);
	presence = $state<GuestPresence[]>([]);
	invite = $state<GuestInviteView | null>(null);
	routePreference = $state<'auto' | 'lan' | 'tunnel'>('auto');
	errorTitle = $state('');
	errorMessage = $state<string | null>(null);
	nowMs = $state(Date.now());
	lyricsStatus = $state<ScreenLyricsStatus>('idle');
	lyricsData = $state<GuestLyrics | null>(null);
	lyricsSource = $state('');
	updateAvailable = $state(false);

	readonly keys: {
		unreachable: string;
		missingToken: string;
		invalidToken: string;
		sessionFailed: string;
		stateFailed: string;
		stopped: string;
		revoked: string;
		removed: string;
		left: string;
		sessionExpired: string;
		title: string;
	};

	private ws: WebSocket | null = null;
	private wsRetryMs = RECONNECT_BASE_MS;
	private retryAfterMs = 0;
	private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
	private fallbackTimer: ReturnType<typeof setInterval> | null = null;
	private fallbackBusy = false;
	private tickTimer: ReturnType<typeof setInterval> | null = null;
	private lyricsRetryTimer: ReturnType<typeof setTimeout> | null = null;
	private anchorPos: number | null = null;
	private anchorAt = 0;
	private anchorRunning = false;
	private lyricsKey = '';
	private disposed = false;
	private token: string | null = null;
	private pwaHandle: PwaRegistrationHandle | null = null;
	private waitingWorker: ServiceWorker | null = null;

	constructor(i18n: GuestTranslator) {
		this.i18n = i18n;
		this.keys = {
			unreachable: this.t('screen.errors.unreachable'),
			missingToken: this.t('screen.errors.missingToken'),
			invalidToken: this.t('screen.errors.invalidToken'),
			sessionFailed: this.t('screen.errors.sessionFailed'),
			stateFailed: this.t('screen.errors.stateFailed'),
			stopped: this.t('screen.errors.stopped'),
			revoked: this.t('screen.errors.revoked'),
			removed: this.t('screen.errors.removed'),
			left: this.t('screen.errors.left'),
			sessionExpired: this.t('screen.errors.sessionExpired'),
			title: this.t('screen.errors.title')
		};
		this.errorTitle = this.keys.title;
	}

	private t(key: MessageKey | string, params?: MessageParams): string {
		return this.i18n.t(key, params);
	}

	get partyName(): string {
		return this.snapshot?.party_name?.trim() || this.t('screen.defaultPartyName');
	}

	get hasError(): boolean {
		return this.errorMessage != null;
	}

	get audioMode(): 'idle' | 'playing' | 'paused' | 'loading' {
		if (!this.snapshot?.current_playback) return 'idle';
		const playback = this.playback;
		if (playback?.playing) return playback.paused ? 'paused' : 'playing';
		if (playback?.preparing) return 'loading';
		return 'idle';
	}

	get currentWaveformPeaks(): number[] {
		const current = this.snapshot?.current_playback;
		const waveform = this.waveform;
		if (!current || !waveform || waveform.peaks.length === 0) return [];
		if (current.playback_id && waveform.playback_id !== current.playback_id) return [];
		return waveform.peaks;
	}

	currentPosition(): number | null {
		if (this.anchorPos == null) return null;
		let position = this.anchorPos;
		if (this.anchorRunning) position += Math.max(0, (this.nowMs - this.anchorAt) / 1000);
		const duration = this.playback?.duration_secs;
		if (duration && duration > 0) position = Math.min(position, duration);
		return position;
	}

	currentProgress(): number {
		const duration = this.playback?.duration_secs;
		if (this.playback?.preparing && this.playback.prepare_progress != null) {
			return Math.max(0, Math.min(1, this.playback.prepare_progress));
		}
		const position = this.currentPosition();
		if (position == null || !duration || duration <= 0) return 0;
		return Math.max(0, Math.min(1, position / duration));
	}

	async start(): Promise<void> {
		this.disposed = false;
		this.token =
			typeof location !== 'undefined' ? readInviteTokenFromHash(location.hash) || null : null;
		const existing = await fetchState();
		let initialSnapshot: PartySnapshot | null = null;
		if (existing.status === 'ok') {
			initialSnapshot = existing.data;
		} else if (existing.status === 'unauthorized') {
			if (!this.token) {
				this.showError(this.keys.missingToken);
				return;
			}
			try {
				const response = await exchangeInviteToken(this.token);
				if (!response.ok) {
					this.showError(
						response.status === 401 ? this.keys.invalidToken : this.keys.sessionFailed
					);
					return;
				}
				clearUrlFragment();
			} catch {
				this.showError(this.keys.unreachable);
				return;
			}
			const afterExchange = await fetchState();
			if (afterExchange.status !== 'ok') {
				this.showError(this.keys.stateFailed);
				return;
			}
			initialSnapshot = afterExchange.data;
		} else {
			this.showError(this.keys.unreachable);
			return;
		}
		this.startScreen(initialSnapshot);
	}

	private startScreen(initialSnapshot: PartySnapshot | null): void {
		this.disposed = false;
		this.errorMessage = null;
		this.connection = 'connecting';
		if (initialSnapshot) this.applySnapshot(initialSnapshot);
		this.nowMs = Date.now();
		if (this.tickTimer) clearInterval(this.tickTimer);
		this.tickTimer = setInterval(() => {
			if (!document.hidden) this.nowMs = Date.now();
		}, 250);
		this.connectWebSocket();
	}

	applySync(data: GuestSyncView): void {
		this.applySnapshot(data.snapshot);
		this.applyPlayback(data.playback);
		this.applyWaveform(data.waveform);
		this.presence = data.presence;
		if (data.invite) this.invite = data.invite;
		this.syncLyrics(true);
	}

	applySnapshot(snapshot: PartySnapshot): void {
		if (!snapshot) return;
		this.snapshot = snapshot;
		if (typeof document !== 'undefined') {
			document.title = this.t('screen.appTitle', { party: this.partyName });
		}
		this.syncLyrics(false);
	}

	applyPlayback(playback: GuestPlaybackView | null): void {
		this.playback = playback;
		if (
			playback &&
			typeof playback.position_secs === 'number' &&
			Number.isFinite(playback.position_secs)
		) {
			this.anchorPos = playback.position_secs;
			this.anchorAt = Date.now();
			this.anchorRunning = Boolean(playback.playing && !playback.paused);
		} else {
			this.anchorPos = null;
			this.anchorRunning = false;
		}
		this.nowMs = Date.now();
	}

	applyWaveform(waveform: GuestWaveformView | null): void {
		if (!waveform) {
			this.waveform = null;
			return;
		}
		const peaks = Array.isArray(waveform.peaks)
			? waveform.peaks.filter((value) => typeof value === 'number' && Number.isFinite(value))
			: [];
		const hasPeaks = Boolean(waveform.playback_id) && peaks.some((value) => value > 0);
		this.waveform = hasPeaks ? { playback_id: waveform.playback_id, peaks } : null;
	}

	applyInvite(invite: GuestInviteView | null): void {
		this.invite = invite;
	}

	applyPresence(list: GuestPresence[]): void {
		this.presence = Array.isArray(list) ? list : [];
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
				this.applyInvite(message.data);
				break;
			case 'error':
			case 'joined':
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

	private connectWebSocket(): void {
		if (this.disposed) return;
		if (
			this.ws &&
			(this.ws.readyState === WebSocket.OPEN || this.ws.readyState === WebSocket.CONNECTING)
		) {
			return;
		}
		const scheme = location.protocol === 'https:' ? 'wss:' : 'ws:';
		let socket: WebSocket;
		try {
			socket = new WebSocket(`${scheme}//${location.host}/ws?screen=1`);
		} catch {
			this.connection = 'reconnecting';
			this.startFallbackPolling();
			this.scheduleReconnect();
			return;
		}
		this.ws = socket;
		socket.onopen = () => {
			if (this.ws !== socket) return;
			this.stopFallbackPolling();
			void this.refreshFallback();
		};
		socket.onmessage = (event) => {
			if (this.ws !== socket) return;
			const message = parseServerMessage(event.data);
			if (!message) return;
			this.handleServerMessage(message);
			if (message.type === 'sync' && this.ws === socket) this.markConnectionLive();
		};
		socket.onclose = (event) => {
			if (this.ws === socket) this.ws = null;
			if (this.disposed) return;
			this.connection = 'reconnecting';
			if (event.code === 4001 || event.code === 4003) {
				this.handleTerminalClose(event.code, event.reason);
				return;
			}
			this.startFallbackPolling();
			if (!this.ws) this.scheduleReconnect();
		};
		socket.onerror = () => {
			try {
				socket.close();
			} catch {
				// onclose reconnects.
			}
		};
	}

	private async refreshFallback(): Promise<void> {
		if (this.disposed || this.fallbackBusy) return;
		this.fallbackBusy = true;
		try {
			const result = await fetchSync();
			if (this.disposed || this.connection === 'live') return;
			if (result.status === 'unauthorized') {
				this.showError(this.keys.sessionExpired);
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

	private startFallbackPolling(): void {
		if (this.fallbackTimer || this.disposed) return;
		this.fallbackTimer = setInterval(() => {
			if (!this.disposed && document.hidden === false) void this.refreshFallback();
		}, FALLBACK_POLL_MS);
	}

	private stopFallbackPolling(): void {
		if (this.fallbackTimer) {
			clearInterval(this.fallbackTimer);
			this.fallbackTimer = null;
		}
	}

	private nextReconnectDelay(): number {
		const base = Math.min(this.wsRetryMs, RECONNECT_MAX_MS);
		const jittered = Math.round(base * (0.5 + Math.random() * 0.5));
		this.wsRetryMs = Math.min(this.wsRetryMs * 2, RECONNECT_MAX_MS);
		return Math.max(250, jittered);
	}

	private scheduleReconnect(overrideDelayMs?: number): void {
		if (this.disposed) return;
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
		if (this.disposed) return;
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
		if (!this.ws || this.ws.readyState !== WebSocket.OPEN) void this.refreshFallback();
	}

	// -------------------------------------------------------------------------
	// Read-only lyrics (TV only)
	// -------------------------------------------------------------------------

	private lyricsKeyForCurrent(): string {
		const current = this.snapshot?.current_playback;
		if (!current) return '';
		return `${current.provider}:${current.source_id}:${current.title}`;
	}

	private clearLyricsRetry(): void {
		if (this.lyricsRetryTimer) {
			clearTimeout(this.lyricsRetryTimer);
			this.lyricsRetryTimer = null;
		}
	}

	syncLyrics(allowRetry: boolean): void {
		const current = this.snapshot?.current_playback;
		if (!current) {
			if (this.lyricsKey || this.lyricsStatus !== 'idle') {
				this.lyricsKey = '';
				this.lyricsStatus = 'idle';
				this.lyricsData = null;
				this.lyricsSource = '';
				this.clearLyricsRetry();
			}
			return;
		}
		const key = this.lyricsKeyForCurrent();
		if (key !== this.lyricsKey) {
			this.lyricsKey = key;
			this.lyricsStatus = 'idle';
			this.lyricsData = null;
			this.lyricsSource = '';
			this.clearLyricsRetry();
		}
		if (this.lyricsStatus === 'loading') return;
		if (
			this.lyricsStatus === 'synced' ||
			this.lyricsStatus === 'plain' ||
			this.lyricsStatus === 'instrumental' ||
			this.lyricsStatus === 'not_found'
		) {
			return;
		}
		if (this.lyricsStatus === 'error' && !allowRetry) return;
		this.lyricsStatus = 'loading';
		this.lyricsData = null;
		this.lyricsSource = '';
		void fetchLyricsCurrent().then((result) => {
			if (this.disposed || this.lyricsKey !== key) return;
			if (result.status === 'unauthorized') {
				this.clearLyricsRetry();
				this.showError(this.keys.sessionExpired);
				return;
			}
			if (result.status === 'not_found') {
				this.lyricsStatus = 'not_found';
				this.lyricsData = {
					status: 'not_found',
					source: 'LRCLIB',
					track_name: null,
					artist_name: null,
					lines: []
				};
				this.lyricsSource = 'LRCLIB';
				return;
			}
			if (result.status === 'ok') {
				this.lyricsData = result.data;
				this.lyricsStatus = result.data.status;
				this.lyricsSource = result.data.source;
				return;
			}
			this.lyricsStatus = 'error';
			this.lyricsData = null;
			this.lyricsSource = '';
			this.clearLyricsRetry();
			this.lyricsRetryTimer = setTimeout(() => {
				this.lyricsRetryTimer = null;
				if (!this.disposed && this.lyricsKey === key && this.lyricsStatus === 'error') {
					this.syncLyrics(true);
				}
			}, LYRICS_RETRY_MS);
		});
	}

	// -------------------------------------------------------------------------
	// Terminal errors / lifecycle
	// -------------------------------------------------------------------------

	showError(message: string): void {
		this.disposed = true;
		this.connection = 'reconnecting';
		this.errorTitle = this.keys.title;
		this.errorMessage = message;
		this.stopFallbackPolling();
		this.clearLyricsRetry();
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
				// Ignore.
			}
		}
	}

	private handleTerminalClose(code: number, reason: string): void {
		if (code === 4001) {
			this.showError(this.keys.stopped);
			return;
		}
		if (reason === 'removed') this.showError(this.keys.removed);
		else if (reason === 'left') this.showError(this.keys.left);
		else this.showError(this.keys.revoked);
	}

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

	attachWindowListeners(): () => void {
		if (typeof window === 'undefined') return () => {};
		const onVisibility = () => {
			if (!document.hidden && !this.disposed) {
				if (!this.ws || this.ws.readyState !== WebSocket.OPEN) this.retryNow();
				this.nowMs = Date.now();
			}
		};
		const onOnline = () => {
			if (!this.disposed) this.retryNow();
		};
		const onOffline = () => {
			if (!this.disposed) this.connection = 'reconnecting';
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
		this.stopFallbackPolling();
		this.clearLyricsRetry();
		if (this.tickTimer) clearInterval(this.tickTimer);
		if (this.reconnectTimer) clearTimeout(this.reconnectTimer);
		if (this.ws) {
			try {
				this.ws.close();
			} catch {
				// Ignore.
			}
			this.ws = null;
		}
		this.pwaHandle?.dispose();
		this.pwaHandle = null;
	}
}

export function createScreenController(i18n: GuestTranslator): ScreenController {
	return new ScreenController(i18n);
}

export function formatQrDataUri(svg: string | null | undefined): string {
	if (!svg || typeof svg !== 'string' || !svg.trim().startsWith('<svg')) return '';
	return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
}

export function parseRetryHeader(response: Response | null): number {
	return response ? parseRetryAfterMs(response) : 0;
}
