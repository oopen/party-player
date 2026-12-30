export type MediaUrlProvider = 'youtube' | 'soundcloud';

export interface DetectedMediaUrl {
	provider: MediaUrlProvider;
	url: string;
}

const MAX_INPUT_CHARS = 2048;
const YOUTUBE_ID = /^[A-Za-z0-9_-]{1,64}$/;
const YOUTUBE_HOSTS = new Set([
	'youtube.com',
	'www.youtube.com',
	'm.youtube.com',
	'music.youtube.com',
	'youtu.be',
	'www.youtu.be'
]);
const SOUNDCLOUD_HOSTS = new Set(['soundcloud.com', 'www.soundcloud.com', 'm.soundcloud.com']);
const SOUNDCLOUD_SHORT_HOST = 'on.soundcloud.com';
const SOUNDCLOUD_RESERVED_FIRST = new Set([
	'sets',
	'users',
	'likes',
	'search',
	'discover',
	'stream',
	'charts',
	'tags',
	'groups',
	'upload',
	'you',
	'messages',
	'notifications',
	'settings',
	'stations',
	'mobile',
	'terms-of-use',
	'pages',
	'people',
	'jobs',
	'imprint',
	'logout',
	'connect',
	'explore',
	'feed',
	'tracks',
	'playlists',
	'albums',
	'comments',
	'reposts',
	'followers',
	'following',
	'popular-tracks'
]);
const SOUNDCLOUD_RESERVED_SECOND = new Set([
	'sets',
	'likes',
	'tracks',
	'reposts',
	'followers',
	'following',
	'popular-tracks',
	'groups',
	'albums',
	'playlists',
	'comments',
	'spotlight'
]);
const URL_CANDIDATE =
	/(?:https?:\/\/[^\s<>"'`]+|(?<![\w.-])(?:www\.|m\.|music\.)?(?:youtube\.com|youtu\.be|soundcloud\.com|on\.soundcloud\.com)\/[^\s<>"'`]+)/gi;

function trimTrailingPunctuation(value: string): string {
	let out = value;
	while (out.length > 0 && /[)\]}>.,;:!]+$/.test(out)) {
		out = out.slice(0, -1);
	}
	return out;
}

function hasRawDotSegment(raw: string): boolean {
	const withoutFragment = raw.split('#')[0] ?? raw;
	const withoutQuery = withoutFragment.split('?')[0] ?? withoutFragment;
	const pathStart = withoutQuery.indexOf('/', withoutQuery.indexOf('://') + 3);
	if (pathStart < 0) return false;
	return withoutQuery
		.slice(pathStart)
		.split('/')
		.some((segment) => segment === '.' || segment === '..');
}

function normalizeCandidate(raw: string, trimPunctuation: boolean): URL | null {
	const trimmed = raw.trim();
	const cleaned = trimPunctuation ? trimTrailingPunctuation(trimmed) : trimmed;
	if (!cleaned || cleaned.length > MAX_INPUT_CHARS) return null;
	if (/[\s\u0000-\u001f\u007f]/.test(cleaned)) return null;
	if (hasRawDotSegment(cleaned)) return null;
	const withScheme = /^https?:\/\//i.test(cleaned) ? cleaned : `https://${cleaned}`;
	let parsed: URL;
	try {
		parsed = new URL(withScheme);
	} catch {
		return null;
	}
	if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') return null;
	if (parsed.username || parsed.password) return null;
	if (parsed.port) return null;
	parsed.protocol = 'https:';
	parsed.hash = '';
	return parsed;
}

function pathSegments(parsed: URL): string[] {
	const path = parsed.pathname.startsWith('/') ? parsed.pathname.slice(1) : parsed.pathname;
	if (!path) return [];
	return path.split('/');
}

function validateYouTubeId(id: string): string | null {
	return YOUTUBE_ID.test(id) ? id : null;
}

function canonicalYouTubeUrl(id: string): DetectedMediaUrl {
	return {
		provider: 'youtube',
		url: `https://www.youtube.com/watch?v=${id}`
	};
}

function parseYouTubeUrl(parsed: URL): DetectedMediaUrl | null {
	const host = parsed.hostname.toLowerCase();
	if (!YOUTUBE_HOSTS.has(host)) return null;
	const segments = pathSegments(parsed);
	if (host === 'youtu.be' || host === 'www.youtu.be') {
		if (segments.length !== 1) return null;
		const id = validateYouTubeId(segments[0] ?? '');
		return id ? canonicalYouTubeUrl(id) : null;
	}
	if (segments.length === 1 && segments[0] === 'watch') {
		const values = parsed.searchParams.getAll('v');
		if (values.length !== 1) return null;
		const id = validateYouTubeId(values[0] ?? '');
		return id ? canonicalYouTubeUrl(id) : null;
	}
	if (
		segments.length === 2 &&
		(segments[0] === 'shorts' || segments[0] === 'live') &&
		validateYouTubeId(segments[1] ?? '')
	) {
		return canonicalYouTubeUrl(segments[1] ?? '');
	}
	return null;
}

function validSoundCloudSegment(segment: string): boolean {
	return (
		Boolean(segment) &&
		segment.length <= 255 &&
		segment !== '.' &&
		segment !== '..' &&
		/^[A-Za-z0-9_.-]+$/.test(segment)
	);
}

function validSoundCloudShortSegment(segment: string): boolean {
	return Boolean(segment) && segment.length <= 255 && /^[A-Za-z0-9_-]+$/.test(segment);
}

function parseSoundCloudUrl(parsed: URL): DetectedMediaUrl | null {
	const host = parsed.hostname.toLowerCase();
	const segments = pathSegments(parsed);
	if (host === SOUNDCLOUD_SHORT_HOST) {
		if (segments.length < 1 || segments.length > 4) return null;
		if (!segments.every(validSoundCloudShortSegment)) return null;
		return {
			provider: 'soundcloud',
			url: `https://${SOUNDCLOUD_SHORT_HOST}/${segments.join('/')}`
		};
	}
	if (!SOUNDCLOUD_HOSTS.has(host)) return null;
	if (segments.length !== 2) return null;
	const [user, track] = segments;
	if (!user || !track) return null;
	if (!validSoundCloudSegment(user) || !validSoundCloudSegment(track)) return null;
	if (SOUNDCLOUD_RESERVED_FIRST.has(user.toLowerCase())) return null;
	if (SOUNDCLOUD_RESERVED_SECOND.has(track.toLowerCase())) return null;
	return {
		provider: 'soundcloud',
		url: `https://soundcloud.com/${user}/${track}`
	};
}

/** Parses a single URL-like string and accepts only allowlisted YouTube/SoundCloud track URLs. */
export function parseMediaUrl(raw: unknown): DetectedMediaUrl | null {
	if (typeof raw !== 'string') return null;
	const text = raw.trim();
	if (!text || text.length > MAX_INPUT_CHARS) return null;
	const parsed = normalizeCandidate(text, false);
	if (!parsed) return null;
	return parseYouTubeUrl(parsed) ?? parseSoundCloudUrl(parsed);
}

/** Detects the first supported YouTube/SoundCloud URL inside pasted/share text. */
export function detectMediaUrl(text: unknown): DetectedMediaUrl | null {
	if (typeof text !== 'string') return null;
	const bounded = text.slice(0, MAX_INPUT_CHARS);
	const trimmed = bounded.trim();
	if (!trimmed) return null;
	const fromWhole = parseMediaUrl(trimmed);
	if (fromWhole) return fromWhole;
	URL_CANDIDATE.lastIndex = 0;
	let match: RegExpExecArray | null;
	while ((match = URL_CANDIDATE.exec(bounded)) !== null) {
		const parsed = normalizeCandidate(match[0], true);
		if (!parsed) continue;
		const detected = parseYouTubeUrl(parsed) ?? parseSoundCloudUrl(parsed);
		if (detected) return detected;
	}
	return null;
}

export function mediaUrlProvider(text: unknown): MediaUrlProvider | null {
	return detectMediaUrl(text)?.provider ?? null;
}

export function isSupportedMediaUrl(text: unknown): boolean {
	return detectMediaUrl(text) !== null;
}
