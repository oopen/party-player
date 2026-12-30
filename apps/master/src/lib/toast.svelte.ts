import { errorMessage } from './api';

export type ToastTone = 'info' | 'success' | 'error' | 'warning';

export interface ToastItem {
	id: number;
	tone: ToastTone;
	title: string;
	detail?: string;
}

const TOAST_TIMEOUT_MS = 4000;
const MAX_TOASTS = 3;
const MAX_TITLE_CHARS = 90;
const MAX_DETAIL_CHARS = 140;

function cleanText(value: string | undefined, maxChars: number): string {
	if (!value) return '';
	const singleLine = value
		.replace(/[\u0000-\u001f\u007f]+/g, ' ')
		.replace(/\s+/g, ' ')
		.trim();
	if (!singleLine) return '';
	return singleLine.length > maxChars
		? `${singleLine.slice(0, maxChars - 1).trimEnd()}…`
		: singleLine;
}

/** Strips raw bridge/developer noise from toast text. */
function cleanDetail(value: string | undefined): string | undefined {
	if (!value) return undefined;
	const trimmed = value.trim();
	if (!trimmed) return undefined;
	if (
		/poisoned|panicked|__TAURI|invoke|TypeError|undefined is not|Cannot read|stack backtrace|at .*\.rs:\d+/i.test(
			trimmed
		)
	) {
		return undefined;
	}
	return cleanText(trimmed, MAX_DETAIL_CHARS) || undefined;
}

class ToastStore {
	items = $state<ToastItem[]>([]);
	private nextId = 0;
	private timers = new Map<number, ReturnType<typeof setTimeout>>();

	push(tone: ToastTone, title: string, detail?: string, timeoutMs = TOAST_TIMEOUT_MS): number {
		const cleanTitle = cleanText(title, MAX_TITLE_CHARS) || 'Something happened';
		const clean = cleanDetail(detail);
		const mergedDetail =
			clean && clean.toLowerCase() !== cleanTitle.toLowerCase() ? clean : undefined;
		const existing = this.items.find(
			(item) => item.title.toLowerCase() === cleanTitle.toLowerCase()
		);
		if (existing) {
			const merged: ToastItem = {
				...existing,
				tone,
				detail: mergedDetail ?? existing.detail
			};
			this.items = [...this.items.filter((item) => item.id !== existing.id), merged];
			this.resetTimer(existing.id, timeoutMs);
			return existing.id;
		}
		const id = ++this.nextId;
		const item: ToastItem = {
			id,
			tone,
			title: cleanTitle,
			detail: mergedDetail
		};
		this.items = [...this.items.slice(-(MAX_TOASTS - 1)), item];
		this.resetTimer(id, timeoutMs);
		return id;
	}

	private resetTimer(id: number, timeoutMs: number) {
		const previous = this.timers.get(id);
		if (previous) clearTimeout(previous);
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
		const detail =
			error === undefined ? undefined : typeof error === 'string' ? error : errorMessage(error);
		return this.push('error', title, detail);
	}

	dismiss(id: number): void {
		const timer = this.timers.get(id);
		if (timer) {
			clearTimeout(timer);
			this.timers.delete(id);
		}
		this.items = this.items.filter((item) => item.id !== id);
	}
}

export const toasts = new ToastStore();
