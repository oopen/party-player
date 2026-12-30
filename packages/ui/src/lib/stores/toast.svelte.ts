import { DEFAULT_MAX_TOASTS, capToasts, cleanToastText } from '@party-player/shared';

export type ToastTone = 'info' | 'success' | 'error' | 'warning';

export interface ToastItem {
	id: number;
	tone: ToastTone;
	title: string;
	detail?: string;
}

export interface ToastStoreOptions {
	maxToasts?: number;
	timeoutMs?: number;
}

const DEFAULT_TIMEOUT_MS = 4000;
const MAX_TITLE_CHARS = 90;
const MAX_DETAIL_CHARS = 140;
const NOISE_PATTERN =
	/poisoned|panicked|__TAURI|invoke|TypeError|undefined is not|Cannot read|stack backtrace|at .*\.rs:\d+/i;

function cleanDetail(value: string | undefined): string | undefined {
	if (!value) return undefined;
	const trimmed = value.trim();
	if (!trimmed) return undefined;
	if (NOISE_PATTERN.test(trimmed)) return undefined;
	return cleanToastText(trimmed, MAX_DETAIL_CHARS);
}

function errorText(error: unknown): string | undefined {
	if (error === undefined || error === null) return undefined;
	if (typeof error === 'string') return error;
	if (error instanceof Error) return error.message;
	if (typeof error === 'object' && 'message' in error) {
		const message = (error as { message?: unknown }).message;
		if (typeof message === 'string') return message;
	}
	return undefined;
}

/** Generic toast store with cap, title dedupe, cleaning and per-toast timeouts. */
export class ToastStore {
	items = $state<ToastItem[]>([]);
	private nextId = 0;
	private timers = new Map<number, ReturnType<typeof setTimeout>>();
	readonly maxToasts: number;
	readonly timeoutMs: number;

	constructor(options: ToastStoreOptions = {}) {
		this.maxToasts =
			typeof options.maxToasts === 'number' && options.maxToasts > 0
				? Math.floor(options.maxToasts)
				: DEFAULT_MAX_TOASTS;
		this.timeoutMs =
			typeof options.timeoutMs === 'number' && options.timeoutMs >= 0
				? options.timeoutMs
				: DEFAULT_TIMEOUT_MS;
	}

	push(tone: ToastTone, title: string, detail?: string, timeoutMs = this.timeoutMs): number {
		const cleanTitle = cleanToastText(title, MAX_TITLE_CHARS) ?? 'Something happened';
		const clean = cleanDetail(detail);
		const mergedDetail =
			clean && clean.toLowerCase() !== cleanTitle.toLowerCase() ? clean : undefined;
		const existing = this.items.find(
			(item) => item.title.toLowerCase() === cleanTitle.toLowerCase()
		);
		if (existing) {
			const updated: ToastItem = {
				...existing,
				tone,
				title: cleanTitle,
				detail: mergedDetail ?? existing.detail
			};
			const remaining = this.items.filter((item) => item.id !== existing.id);
			this.items = capToasts([...remaining, updated], this.maxToasts);
			this.resetTimer(existing.id, timeoutMs);
			return existing.id;
		}
		const id = ++this.nextId;
		const item: ToastItem = { id, tone, title: cleanTitle, detail: mergedDetail };
		this.items = capToasts([...this.items, item], this.maxToasts);
		if (timeoutMs > 0) this.resetTimer(id, timeoutMs);
		return id;
	}

	private resetTimer(id: number, timeoutMs: number) {
		const previous = this.timers.get(id);
		if (previous) clearTimeout(previous);
		if (timeoutMs <= 0) {
			this.timers.delete(id);
			return;
		}
		this.timers.set(
			id,
			setTimeout(() => this.dismiss(id), timeoutMs)
		);
	}

	info(title: string, detail?: string): number {
		return this.push('info', title, detail);
	}

	success(title: string, detail?: string): number {
		return this.push('success', title, detail);
	}

	warning(title: string, detail?: string): number {
		return this.push('warning', title, detail);
	}

	error(title: string, error?: unknown): number {
		return this.push('error', title, errorText(error));
	}

	dismiss(id: number): void {
		const timer = this.timers.get(id);
		if (timer) {
			clearTimeout(timer);
			this.timers.delete(id);
		}
		this.items = this.items.filter((item) => item.id !== id);
	}

	clear(): void {
		for (const timer of this.timers.values()) clearTimeout(timer);
		this.timers.clear();
		this.items = [];
	}
}

export function createToastStore(options: ToastStoreOptions = {}): ToastStore {
	return new ToastStore(options);
}

export const toasts = new ToastStore();
