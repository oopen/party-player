import { clsx, type ClassValue } from 'clsx';
import { twMerge } from 'tailwind-merge';
import {
	artworkGradientIndex,
	avatarGradientIndex,
	clamp,
	clamp01,
	initials,
	seedIndex,
	truncate
} from '@party-player/shared';

export { clamp, clamp01, initials, seedIndex, truncate };

export function cn(...inputs: ClassValue[]): string {
	return twMerge(clsx(inputs));
}

/** Deterministic gradient class for avatars (defined in base.css). */
export function avatarGradientClass(seed: string): string {
	return `pp-avatar-g-${avatarGradientIndex(seed)}`;
}

/** Deterministic gradient class for artwork placeholders (defined in base.css). */
export function artworkGradientClass(seed: string): string {
	return `pp-art-g-${artworkGradientIndex(seed)}`;
}

export function finiteNumber(value: unknown, fallback = 0): number {
	return typeof value === 'number' && Number.isFinite(value) ? value : fallback;
}
