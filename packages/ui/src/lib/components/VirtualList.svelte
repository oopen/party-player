<script lang="ts">
	import type { Snippet } from 'svelte';
	import {
		VIRTUAL_LIST_OVERSCAN,
		VIRTUAL_LIST_THRESHOLD,
		computeWindow,
		isNearBottom
	} from '@party-player/shared';
	import { useI18n } from '../i18n/svelte.svelte';
	import { cn } from '../utils';

	type Props = {
		items: unknown[];
		itemHeight: number;
		ariaLabel?: string;
		overscan?: number;
		threshold?: number;
		class?: string;
		viewportClass?: string;
		onEndReached?: () => void;
		endThresholdPx?: number;
		key?: (item: unknown, index: number) => string | number;
		children: Snippet<[unknown, number]>;
	};

	let {
		items,
		itemHeight,
		ariaLabel,
		overscan = VIRTUAL_LIST_OVERSCAN,
		threshold = VIRTUAL_LIST_THRESHOLD,
		class: className = '',
		viewportClass = 'h-80',
		onEndReached,
		endThresholdPx = 240,
		key,
		children
	}: Props = $props();

	const i18n = useI18n();
	const resolvedLabel = $derived(ariaLabel ?? i18n.t('ui.virtualListLabel'));
	const virtualized = $derived(items.length > threshold);
	let viewportEl: HTMLDivElement | undefined = $state();
	let scrollTop = $state(0);
	let viewportHeight = $state(0);
	let endReachedArmed = $state(true);

	$effect(() => {
		const element = viewportEl;
		if (!element) return;
		const updateHeight = () => {
			viewportHeight = element.clientHeight;
		};
		updateHeight();
		let observer: ResizeObserver | null = null;
		if (typeof ResizeObserver !== 'undefined') {
			observer = new ResizeObserver(updateHeight);
			observer.observe(element);
		}
		if (typeof window !== 'undefined') window.addEventListener('resize', updateHeight);
		return () => {
			observer?.disconnect();
			if (typeof window !== 'undefined') window.removeEventListener('resize', updateHeight);
		};
	});

	const effectiveViewportHeight = $derived(
		viewportHeight > 0 ? viewportHeight : Math.max(itemHeight, itemHeight * 6)
	);
	const windowInfo = $derived(
		computeWindow({
			itemCount: items.length,
			rowHeight: itemHeight,
			viewportHeight: effectiveViewportHeight,
			scrollTop,
			overscan
		})
	);
	const visibleRows = $derived.by(() => {
		const out: Array<{ item: unknown; index: number; key: string | number }> = [];
		for (let index = windowInfo.startIndex; index < windowInfo.endIndex; index += 1) {
			const item = items[index];
			out.push({
				item,
				index,
				key: key ? key(item, index) : index
			});
		}
		return out;
	});

	function handleScroll(event: Event) {
		const element = event.currentTarget as HTMLDivElement;
		scrollTop = element.scrollTop;
		if (!onEndReached) return;
		const near = isNearBottom(
			element.scrollTop,
			element.clientHeight || effectiveViewportHeight,
			element.scrollHeight || windowInfo.totalHeight,
			endThresholdPx
		);
		if (near && endReachedArmed) {
			endReachedArmed = false;
			onEndReached();
		} else if (!near) {
			endReachedArmed = true;
		}
	}

	function positionRow(node: HTMLElement, top: number) {
		node.style.transform = `translateY(${top}px)`;
		return {
			update(nextTop: number) {
				node.style.transform = `translateY(${nextTop}px)`;
			}
		};
	}

	function setListHeight(node: HTMLElement, height: number) {
		node.style.height = `${height}px`;
		return {
			update(nextHeight: number) {
				node.style.height = `${nextHeight}px`;
			}
		};
	}

	function setRowHeight(node: HTMLElement, height: number) {
		node.style.height = `${height}px`;
		return {
			update(nextHeight: number) {
				node.style.height = `${nextHeight}px`;
			}
		};
	}
</script>

{#if !virtualized}
	<ul role="list" aria-label={resolvedLabel} class={cn('flex flex-col gap-1.5', className)}>
		{#each items as item, index (key ? key(item, index) : index)}
			<li>{@render children(item, index)}</li>
		{/each}
	</ul>
{:else}
	<div
		bind:this={viewportEl}
		class={cn('pp-virtual-viewport', viewportClass, className)}
		role="list"
		aria-label={resolvedLabel}
		onscroll={handleScroll}
	>
		<div class="pp-virtual-list" use:setListHeight={windowInfo.totalHeight}>
			{#each visibleRows as row (row.key)}
				<div
					class="pp-virtual-row"
					role="listitem"
					use:positionRow={row.index * itemHeight}
					use:setRowHeight={itemHeight}
				>
					{@render children(row.item, row.index)}
				</div>
			{/each}
		</div>
	</div>
{/if}
