import { cn } from './utils';

export type ButtonVariant =
	'primary' | 'secondary' | 'ghost' | 'danger' | 'dangerGhost' | 'success' | 'sky';
export type ButtonSize = 'xs' | 'sm' | 'md' | 'lg' | 'icon' | 'iconSm';

const BASE =
	'inline-flex shrink-0 select-none items-center justify-center gap-1.5 whitespace-nowrap font-semibold ' +
	'transition duration-150 ease-out focus-visible:outline-none focus-visible:ring-2 ' +
	'focus-visible:ring-fuchsia-400/80 focus-visible:ring-offset-2 focus-visible:ring-offset-[#07060c] ' +
	'disabled:pointer-events-none disabled:opacity-40 active:scale-[0.97]';

const VARIANTS: Record<ButtonVariant, string> = {
	primary:
		'bg-accent-gradient text-white shadow-[0_12px_32px_-12px_rgba(217,70,239,0.7)] hover:brightness-110',
	secondary:
		'border border-white/10 bg-white/[0.06] text-white/90 hover:border-white/20 hover:bg-white/[0.11]',
	ghost: 'text-white/65 hover:bg-white/[0.07] hover:text-white',
	danger:
		'border border-rose-400/25 bg-rose-500/10 text-rose-100 hover:border-rose-400/45 hover:bg-rose-500/20',
	dangerGhost: 'text-rose-200/75 hover:bg-rose-500/15 hover:text-rose-100',
	success:
		'border border-emerald-400/25 bg-emerald-500/15 text-emerald-50 hover:border-emerald-400/45 hover:bg-emerald-500/25',
	sky: 'border border-sky-400/25 bg-sky-500/10 text-sky-100 hover:border-sky-400/40 hover:bg-sky-500/20'
};

const SIZES: Record<ButtonSize, string> = {
	xs: 'h-7 rounded-full px-2.5 text-[11px]',
	sm: 'h-9 rounded-full px-3.5 text-[13px]',
	md: 'h-10 rounded-full px-4 text-sm',
	lg: 'h-12 rounded-full px-5 text-sm',
	icon: 'h-10 w-10 rounded-full',
	iconSm: 'h-8 w-8 rounded-full'
};

export function buttonClass(
	variant: ButtonVariant = 'secondary',
	size: ButtonSize = 'md',
	extra?: string
): string {
	return cn(BASE, VARIANTS[variant], SIZES[size], extra);
}

export const EYEBROW = 'text-[11px] font-semibold uppercase tracking-[0.18em] text-white/40';

export const BADGE =
	'inline-flex items-center gap-1.5 rounded-full border border-white/[0.08] bg-white/[0.05] ' +
	'px-2.5 py-1 text-[11px] font-semibold text-white/70';

export const INPUT =
	'w-full rounded-2xl border border-white/10 bg-black/25 px-4 py-2.5 text-sm text-white ' +
	'placeholder:text-white/30 outline-none transition focus:border-fuchsia-400/60 focus:ring-2 focus:ring-fuchsia-400/20';

export const LABEL = 'block text-[11px] font-semibold uppercase tracking-[0.16em] text-white/40';

export const ICON_TILE =
	'flex h-10 w-10 shrink-0 items-center justify-center rounded-2xl border border-white/[0.07] bg-white/[0.05] text-white/75';

/** Clamps a number into the given inclusive range. */
export function clamp(value: number, min: number, max: number): number {
	return Math.min(max, Math.max(min, value));
}

/** Clamps a volume-like value into `0..1`. */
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

export function avatarGradient(seed: string): string {
	return AVATAR_GRADIENTS[seedIndex(seed || 'guest', AVATAR_GRADIENTS.length)];
}

export function artworkGradient(seed: string): string {
	return ARTWORK_GRADIENTS[seedIndex(seed || 'track', ARTWORK_GRADIENTS.length)];
}

/** Returns one or two uppercase initials for a display name. */
export function initials(name: string | null | undefined): string {
	const parts = (name ?? '').trim().split(/\s+/).filter(Boolean);
	if (parts.length === 0) return '?';
	const first = parts[0].charAt(0);
	const last = parts.length > 1 ? parts[parts.length - 1].charAt(0) : '';
	return `${first}${last}`.toUpperCase();
}
