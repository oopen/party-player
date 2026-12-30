import { cleanText } from '@party-player/shared';

export const PARTICIPANT_KEY = 'party-player.participant-id';
export const NICKNAME_KEY = 'party-player.nickname';
export const SKIP_NOTICE_STORAGE_KEY = 'party-player.skip-notice-playback';
export const MAX_PROPOSAL_TITLE_CHARS = 120;

export function loadStoredParticipant(): string | null {
	try {
		return sessionStorage.getItem(PARTICIPANT_KEY);
	} catch {
		return null;
	}
}

export function storeParticipantValue(id: string | null): void {
	try {
		if (id) sessionStorage.setItem(PARTICIPANT_KEY, id);
		else sessionStorage.removeItem(PARTICIPANT_KEY);
	} catch {
		// Storage can be unavailable in private modes; the in-memory id still works.
	}
}

export function loadStoredNickname(): string {
	try {
		return localStorage.getItem(NICKNAME_KEY) || '';
	} catch {
		return '';
	}
}

export function storeNicknameValue(name: string): void {
	try {
		if (name) localStorage.setItem(NICKNAME_KEY, name);
		else localStorage.removeItem(NICKNAME_KEY);
	} catch {
		// Best-effort convenience only.
	}
}

export function loadStoredSkipNotice(): string {
	try {
		return localStorage.getItem(SKIP_NOTICE_STORAGE_KEY) || '';
	} catch {
		return '';
	}
}

export function storeSkipNoticeValue(key: string): void {
	try {
		if (key) localStorage.setItem(SKIP_NOTICE_STORAGE_KEY, key);
		else localStorage.removeItem(SKIP_NOTICE_STORAGE_KEY);
	} catch {
		// Storage can be unavailable; in-memory tracking still prevents replay noise.
	}
}

export function tapFeedback(durationMs = 12): void {
	try {
		if (typeof navigator !== 'undefined' && typeof navigator.vibrate === 'function') {
			navigator.vibrate(durationMs);
		}
	} catch {
		// Haptics are optional and unavailable on most desktops.
	}
}

export function readInviteTokenFromHash(hash = location.hash): string {
	let raw = hash ? hash.replace(/^#/, '') : '';
	if (raw.startsWith('t=')) raw = raw.slice(2);
	try {
		raw = decodeURIComponent(raw);
	} catch {
		// Keep the raw value if it is not valid percent-encoding.
	}
	return raw.trim();
}

export function clearUrlFragment(): void {
	try {
		history.replaceState(null, '', location.pathname + location.search);
	} catch {
		// Non-fatal: the token is only in this tab's address bar.
	}
}

/** Computes the app base path (works when served at /, /join, /screen or a subpath). */
export function appBasePath(pathname = location.pathname): string {
	if (pathname.endsWith('/')) return pathname;
	if (/\/(?:join|screen)$/.test(pathname)) {
		const index = pathname.lastIndexOf('/');
		return pathname.slice(0, index + 1) || '/';
	}
	const lastSlash = pathname.lastIndexOf('/');
	return pathname.slice(0, lastSlash + 1) || '/';
}

export function screenHref(inviteHash: string, inviteToken: string | null): string {
	const base = appBasePath();
	const hash =
		inviteHash && inviteHash.length > 1 ? inviteHash : inviteToken ? `#${inviteToken}` : '';
	return `${base}screen${hash}`;
}

export function truncateProposalTitle(value: unknown): string {
	const clean = cleanText(value);
	const chars = Array.from(clean);
	if (chars.length === 0) return '';
	if (chars.length <= MAX_PROPOSAL_TITLE_CHARS) return chars.join('');
	return `${chars.slice(0, MAX_PROPOSAL_TITLE_CHARS - 1).join('')}…`;
}
