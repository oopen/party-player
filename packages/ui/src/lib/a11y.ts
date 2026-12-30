export const FOCUSABLE_SELECTOR = [
	'a[href]',
	'area[href]',
	'button:not([disabled])',
	'input:not([disabled]):not([type="hidden"])',
	'select:not([disabled])',
	'textarea:not([disabled])',
	'iframe',
	'object',
	'embed',
	'[contenteditable="true"]',
	'[tabindex]:not([tabindex="-1"])'
].join(',');

export function getFocusable(root: HTMLElement): HTMLElement[] {
	const nodes = Array.from(root.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR));
	return nodes.filter((node) => {
		if (node.hasAttribute('disabled') || node.getAttribute('aria-hidden') === 'true') return false;
		if (node.closest('[hidden]') || node.closest('[inert]')) return false;
		if (typeof node.getClientRects === 'function') {
			const rects = node.getClientRects();
			if (
				rects.length === 0 &&
				node.offsetParent === null &&
				!node.hasAttribute('data-test-visible')
			) {
				// jsdom returns empty rects for every element; only skip when a real layout engine
				// explicitly reports the element as hidden through offsetParent/rects.
				if (typeof window !== 'undefined' && window.navigator.userAgent.includes('jsdom')) {
					return true;
				}
				return false;
			}
		}
		return true;
	});
}

export interface FocusTrapOptions {
	onEscape: () => void;
	initialFocus?: HTMLElement | null;
	restoreFocus?: boolean;
	lockScroll?: boolean;
}

/**
 * Activates a modal focus trap on `panel`: focuses the initial target, keeps Tab /
 * Shift+Tab inside the panel, closes on Escape and restores the previously focused
 * element on cleanup. Uses CSSOM-free class toggles so strict CSP is preserved.
 */
export function activateFocusTrap(panel: HTMLElement, options: FocusTrapOptions): () => void {
	const previous =
		typeof document !== 'undefined' && document.activeElement instanceof HTMLElement
			? document.activeElement
			: null;
	const locked = options.lockScroll !== false;
	if (locked && typeof document !== 'undefined') document.body.classList.add('pp-modal-open');

	const focusInitial = () => {
		if (options.initialFocus && panel.contains(options.initialFocus)) {
			options.initialFocus.focus();
			return;
		}
		const autofocus = panel.querySelector<HTMLElement>('[autofocus]');
		if (autofocus) {
			autofocus.focus();
			return;
		}
		const focusable = getFocusable(panel);
		if (focusable.length > 0) {
			focusable[0]?.focus();
			return;
		}
		if (!panel.hasAttribute('tabindex')) panel.setAttribute('tabindex', '-1');
		panel.focus();
	};

	const handleKeydown = (event: KeyboardEvent) => {
		if (event.key === 'Escape') {
			event.preventDefault();
			event.stopPropagation();
			options.onEscape();
			return;
		}
		if (event.key !== 'Tab') return;
		const focusable = getFocusable(panel);
		if (focusable.length === 0) {
			event.preventDefault();
			panel.focus();
			return;
		}
		const first = focusable[0] as HTMLElement;
		const last = focusable[focusable.length - 1] as HTMLElement;
		const active = document.activeElement as HTMLElement | null;
		if (event.shiftKey) {
			if (!active || active === first || !panel.contains(active)) {
				event.preventDefault();
				last.focus();
			}
		} else if (!active || active === last || !panel.contains(active)) {
			event.preventDefault();
			first.focus();
		}
	};

	const handleFocusIn = (event: FocusEvent) => {
		if (event.target instanceof Node && !panel.contains(event.target)) {
			const focusable = getFocusable(panel);
			(focusable[0] ?? panel).focus();
		}
	};

	document.addEventListener('keydown', handleKeydown, true);
	document.addEventListener('focusin', handleFocusIn, true);
	focusInitial();

	return () => {
		document.removeEventListener('keydown', handleKeydown, true);
		document.removeEventListener('focusin', handleFocusIn, true);
		if (locked) document.body.classList.remove('pp-modal-open');
		if (options.restoreFocus !== false && previous && previous.isConnected) {
			try {
				previous.focus();
			} catch {
				// Focus restore is best-effort in odd embedded WebViews.
			}
		}
	};
}

/** Checks whether focus currently lives inside `container`. */
export function isFocusInside(container: HTMLElement): boolean {
	return (
		typeof document !== 'undefined' &&
		document.activeElement instanceof Node &&
		container.contains(document.activeElement)
	);
}
