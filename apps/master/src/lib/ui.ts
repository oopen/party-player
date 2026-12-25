import { cn } from './utils';

export type ButtonVariant = 'primary' | 'secondary' | 'ghost' | 'danger' | 'success';
export type ButtonSize = 'sm' | 'md';

const BASE =
	'inline-flex items-center justify-center gap-2 rounded-xl font-semibold transition duration-150 ' +
	'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-violet-400/80 focus-visible:ring-offset-2 ' +
	'focus-visible:ring-offset-slate-950 disabled:cursor-not-allowed disabled:opacity-40 active:scale-[0.98]';

const VARIANTS: Record<ButtonVariant, string> = {
	primary:
		'bg-gradient-to-r from-violet-500 via-fuchsia-500 to-orange-400 text-white shadow-lg shadow-fuchsia-500/20 hover:brightness-110',
	secondary:
		'border border-white/10 bg-white/[0.06] text-slate-100 hover:border-white/20 hover:bg-white/[0.1]',
	ghost: 'text-slate-300 hover:bg-white/[0.07] hover:text-white',
	danger:
		'border border-rose-400/30 bg-rose-500/15 text-rose-100 hover:border-rose-400/50 hover:bg-rose-500/25',
	success:
		'border border-emerald-400/30 bg-emerald-500/15 text-emerald-100 hover:border-emerald-400/50 hover:bg-emerald-500/25'
};

const SIZES: Record<ButtonSize, string> = {
	sm: 'px-2.5 py-1.5 text-xs',
	md: 'px-3.5 py-2 text-sm'
};

export function buttonClass(
	variant: ButtonVariant = 'secondary',
	size: ButtonSize = 'md',
	extra?: string
): string {
	return cn(BASE, VARIANTS[variant], SIZES[size], extra);
}

export const CARD =
	'rounded-2xl border border-white/10 bg-slate-900/60 shadow-2xl shadow-black/30 backdrop-blur-xl';
export const CARD_HEADER = 'flex items-center gap-3 border-b border-white/[0.07] px-5 py-4';
export const CARD_BODY = 'px-5 py-4';
export const INPUT =
	'w-full rounded-xl border border-white/10 bg-slate-950/60 px-3 py-2 text-sm text-slate-100 placeholder:text-slate-500 ' +
	'outline-none transition focus:border-violet-400/60 focus:ring-2 focus:ring-violet-400/20';
export const LABEL = 'mb-1.5 block text-[11px] font-semibold uppercase tracking-[0.14em] text-slate-400';
export const BADGE =
	'inline-flex items-center gap-1 rounded-full border border-white/10 bg-white/[0.05] px-2.5 py-1 text-[11px] font-semibold text-slate-300';
