export interface VirtualWindowInput {
	itemCount: number;
	rowHeight: number;
	viewportHeight: number;
	scrollTop: number;
	overscan?: number;
}

export interface VirtualWindow {
	startIndex: number;
	endIndex: number;
	/** Number of rows rendered (endIndex - startIndex). */
	visibleCount: number;
	/** Pixel offset of the first rendered row from the top of the scroll content. */
	offsetTop: number;
	/** Total scrollable height of all rows. */
	totalHeight: number;
	/** Overscan rows included above and below the viewport. */
	overscan: number;
}

export const VIRTUAL_LIST_THRESHOLD = 40;
export const VIRTUAL_LIST_OVERSCAN = 6;

/** Pure window math for the shared VirtualList component (no DOM dependencies). */
export function computeWindow(input: VirtualWindowInput): VirtualWindow {
	const itemCount = Number.isFinite(input.itemCount) ? Math.max(0, Math.floor(input.itemCount)) : 0;
	const rowHeight = Number.isFinite(input.rowHeight) && input.rowHeight > 0 ? input.rowHeight : 1;
	const viewportHeight =
		Number.isFinite(input.viewportHeight) && input.viewportHeight > 0 ? input.viewportHeight : 0;
	const overscan =
		typeof input.overscan === 'number' && Number.isFinite(input.overscan)
			? Math.max(0, Math.floor(input.overscan))
			: VIRTUAL_LIST_OVERSCAN;
	const totalHeight = itemCount * rowHeight;
	if (itemCount === 0) {
		return {
			startIndex: 0,
			endIndex: 0,
			visibleCount: 0,
			offsetTop: 0,
			totalHeight: 0,
			overscan
		};
	}
	const rawScroll = Number.isFinite(input.scrollTop) ? input.scrollTop : 0;
	const scrollTop = Math.min(Math.max(0, rawScroll), Math.max(0, totalHeight - viewportHeight));
	const firstVisible = Math.floor(scrollTop / rowHeight);
	const visibleRows = Math.max(1, Math.ceil(viewportHeight / rowHeight));
	const startIndex = Math.max(0, firstVisible - overscan);
	const endIndex = Math.min(itemCount, firstVisible + visibleRows + overscan);
	return {
		startIndex,
		endIndex,
		visibleCount: Math.max(0, endIndex - startIndex),
		offsetTop: startIndex * rowHeight,
		totalHeight,
		overscan
	};
}

/** Returns true when the scroll position is within `thresholdPx` of the bottom. */
export function isNearBottom(
	scrollTop: number,
	clientHeight: number,
	scrollHeight: number,
	thresholdPx = 240
): boolean {
	if (
		!Number.isFinite(scrollTop) ||
		!Number.isFinite(clientHeight) ||
		!Number.isFinite(scrollHeight)
	) {
		return false;
	}
	return scrollTop + clientHeight >= scrollHeight - Math.max(0, thresholdPx);
}
