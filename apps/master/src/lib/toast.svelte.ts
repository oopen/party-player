import { ToastStore } from '@party-player/ui';
import { errorMessage } from './api';

export type { ToastItem, ToastTone } from '@party-player/ui';

class MasterToastStore extends ToastStore {
	override error(title: string, error?: unknown): number {
		const detail =
			error === undefined ? undefined : typeof error === 'string' ? error : errorMessage(error);
		return this.push('error', title, detail);
	}
}

export const toasts = new MasterToastStore();
