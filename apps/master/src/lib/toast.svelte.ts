import { errorMessage } from './api';

export type ToastTone = 'info' | 'success' | 'error' | 'warning';

export interface ToastItem {
	id: number;
	tone: ToastTone;
	title: string;
	detail?: string;
}

const TOAST_TIMEOUT_MS = 5000;
const MAX_TOASTS = 4;

/** Strips raw bridge/developer noise from secondary toast details. */
function cleanDetail(value: string | undefined): string | undefined {
	if (!value) return undefined;
	const trimmed = value.trim();
	if (!trimmed) return undefined;
	if (/poisoned|panicked|__TAURI|invoke|TypeError|undefined is not|Cannot read/i.test(trimmed)) {
		return undefined;
	}
	return trimmed.length > 160 ? `${trimmed.slice(0, 157)}…` : trimmed;
}

class ToastStore {
	items = $state<ToastItem[]>([]);
	private nextId = 0;
	private timers = new Map<number, ReturnType<typeof setTimeout>>();

	push(tone: ToastTone, title: string, detail?: string, timeoutMs = TOAST_TIMEOUT_MS): number {
		const id = ++this.nextId;
		const cleanTitle = title.trim() || 'Something happened';
		const clean = cleanDetail(detail);
		const item: ToastItem = {
			id,
			tone,
			title: cleanTitle,
			detail: clean && clean !== cleanTitle ? clean : undefined
		};
		this.items = [...this.items.slice(-(MAX_TOASTS - 1)), item];
		const timer = setTimeout(() => this.dismiss(id), timeoutMs);
		this.timers.set(id, timer);
		return id;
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
