export interface PwaRegistrationHandle {
	update(worker: ServiceWorker | null): void;
	dispose(): void;
}

/**
 * Registers the generated service worker only in secure contexts (HTTPS tunnel or loopback).
 * Plain LAN HTTP fails silently because browsers forbid service workers there; hashed assets
 * still benefit from immutable HTTP caching.
 */
export function registerGuestServiceWorker(options: {
	onUpdate: (worker: ServiceWorker) => void;
}): PwaRegistrationHandle | null {
	if (typeof window === 'undefined' || !('serviceWorker' in navigator)) return null;
	if (!window.isSecureContext) return null;
	let disposed = false;
	let reloadOnControllerChange = false;
	const handleControllerChange = () => {
		if (!reloadOnControllerChange) return;
		reloadOnControllerChange = false;
		location.reload();
	};
	const register = async () => {
		try {
			const base = document.baseURI;
			const swUrl = new URL(
				'sw.js',
				base.endsWith('/') ? base : base.replace(/[^/]*$/, '')
			).toString();
			const registration = await navigator.serviceWorker.register(swUrl, { scope: './' });
			const watch = (worker: ServiceWorker | null) => {
				if (!worker || disposed) return;
				worker.addEventListener('statechange', () => {
					if (disposed) return;
					if (worker.state === 'installed' && navigator.serviceWorker.controller) {
						options.onUpdate(worker);
					}
				});
			};
			if (registration.waiting && navigator.serviceWorker.controller) {
				options.onUpdate(registration.waiting);
			}
			watch(registration.installing);
			registration.addEventListener('updatefound', () => watch(registration.installing));
			navigator.serviceWorker.addEventListener('controllerchange', handleControllerChange);
		} catch {
			// Registration can fail on restricted contexts/networks; keep the app usable.
		}
	};
	void register();
	return {
		update(worker) {
			if (!worker) return;
			reloadOnControllerChange = true;
			worker.postMessage({ type: 'SKIP_WAITING' });
		},
		dispose() {
			disposed = true;
			navigator.serviceWorker.removeEventListener('controllerchange', handleControllerChange);
		}
	};
}
