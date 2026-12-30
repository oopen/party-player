/** Cleans arbitrary untrusted text: strips control characters, collapses whitespace and trims. */
export function cleanText(value: unknown): string {
	if (typeof value !== 'string') return '';
	return value
		.replace(/[\u0000-\u001f\u007f]/g, ' ')
		.replace(/\s+/g, ' ')
		.trim();
}

/** Canonical artist text: bounded, control-free and omitted when blank. */
export function cleanArtist(value: unknown): string | null {
	const clean = cleanText(value);
	if (!clean) return null;
	const chars = Array.from(clean);
	if (chars.length === 0) return null;
	return chars.length > 200 ? chars.slice(0, 200).join('').trim() || null : chars.join('');
}

/** Validates/normalizes the explicit artist filter (max 200 Unicode scalars). */
export function normalizeArtistFilter(value: string | null | undefined): string | null {
	const clean = cleanArtist(value);
	if (!clean) return null;
	const chars = Array.from(clean);
	const bounded = chars.slice(0, 200).join('').trim();
	return bounded || null;
}

/** Returns a string only when it is a safe same-origin absolute path (never external). */
export function safeSameOriginPath(value: unknown, maxChars = 512): string | null {
	if (typeof value !== 'string') return null;
	const trimmed = value.trim();
	if (!trimmed || trimmed.length > maxChars) return null;
	if (trimmed.startsWith('//')) return null;
	if (/[\u0000-\u001f\u007f\s\\]/.test(trimmed)) return null;
	return trimmed.startsWith('/') ? trimmed : null;
}

/** Clamps a number into the given inclusive range. */
export function clamp(value: number, min: number, max: number): number {
	return Math.min(max, Math.max(min, value));
}

/** Clamps a volume-like value into `0..1`; non-finite values collapse to 0. */
export function clamp01(value: number): number {
	if (!Number.isFinite(value)) return 0;
	return Math.min(1, Math.max(0, value));
}

/** Stable non-negative hash used to pick deterministic colors for a name. */
export function seedIndex(seed: string, length: number): number {
	let hash = 2166136261;
	for (let index = 0; index < seed.length; index += 1) {
		hash ^= seed.charCodeAt(index);
		hash = Math.imul(hash, 16777619);
	}
	return Math.abs(hash) % Math.max(1, length);
}

const AVATAR_GRADIENTS = [
	'linear-gradient(135deg, #8b5cf6, #d946ef)',
	'linear-gradient(135deg, #d946ef, #fb923c)',
	'linear-gradient(135deg, #6366f1, #a855f7)',
	'linear-gradient(135deg, #ec4899, #f97316)',
	'linear-gradient(135deg, #7c3aed, #ec4899)',
	'linear-gradient(135deg, #a21caf, #fb7185)'
];

const ARTWORK_GRADIENTS = [
	'linear-gradient(140deg, #7c3aed 0%, #d946ef 55%, #fb923c 115%)',
	'linear-gradient(140deg, #4f46e5 0%, #a855f7 50%, #ec4899 110%)',
	'linear-gradient(140deg, #c026d3 0%, #e879f9 45%, #fb923c 110%)',
	'linear-gradient(140deg, #6d28d9 0%, #db2777 60%, #f97316 115%)',
	'linear-gradient(140deg, #9333ea 0%, #e879f9 50%, #f43f5e 115%)',
	'linear-gradient(140deg, #7e22ce 0%, #c026d3 55%, #fb923c 115%)'
];

export const AVATAR_GRADIENT_COUNT = AVATAR_GRADIENTS.length;
export const ARTWORK_GRADIENT_COUNT = ARTWORK_GRADIENTS.length;

export function avatarGradient(seed: string): string {
	return AVATAR_GRADIENTS[seedIndex(seed || 'guest', AVATAR_GRADIENTS.length)];
}

export function artworkGradient(seed: string): string {
	return ARTWORK_GRADIENTS[seedIndex(seed || 'track', ARTWORK_GRADIENTS.length)];
}

export function avatarGradientIndex(seed: string): number {
	return seedIndex(seed || 'guest', AVATAR_GRADIENTS.length);
}

export function artworkGradientIndex(seed: string): number {
	return seedIndex(seed || 'track', ARTWORK_GRADIENTS.length);
}

/** Returns one or two uppercase initials for a display name. */
export function initials(name: string | null | undefined): string {
	const parts = cleanText(name ?? '')
		.split(/\s+/)
		.filter(Boolean);
	if (parts.length === 0) return '?';
	const chars = Array.from(parts[0]);
	const first = chars[0] ?? '';
	const lastChars = parts.length > 1 ? Array.from(parts[parts.length - 1]) : [];
	const last = lastChars[0] ?? '';
	return `${first}${last}`.toUpperCase() || '?';
}

/** Unicode-aware truncation with an ellipsis; control characters are stripped. */
export function truncate(value: unknown, maxChars: number, ellipsis = '…'): string {
	const clean = cleanText(value);
	if (!clean || maxChars <= 0) return '';
	const chars = Array.from(clean);
	if (chars.length <= maxChars) return chars.join('');
	if (maxChars <= Array.from(ellipsis).length)
		return Array.from(ellipsis).slice(0, maxChars).join('');
	return `${chars
		.slice(0, maxChars - Array.from(ellipsis).length)
		.join('')
		.trimEnd()}${ellipsis}`;
}
