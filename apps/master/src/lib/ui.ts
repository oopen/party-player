import { cn } from './utils';

export {
	artworkGradient,
	avatarGradient,
	clamp,
	clamp01,
	initials,
	seedIndex
} from '@party-player/shared';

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
