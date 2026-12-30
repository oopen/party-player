<script lang="ts">
	import type { Snippet } from 'svelte';
	import { MoreHorizontal } from '@lucide/svelte';
	import type { DropdownMenuItem } from '../types';
	import { cn } from '../utils';
	import { useI18n } from '../i18n/svelte.svelte';

	type Props = {
		label: string;
		items: DropdownMenuItem[];
		align?: 'start' | 'end';
		class?: string;
		open?: boolean;
		onSelect?: (item: DropdownMenuItem) => void;
		trigger?: Snippet;
	};

	let {
		label,
		items,
		align = 'end',
		class: className = '',
		open = $bindable(false),
		onSelect,
		trigger
	}: Props = $props();

	const i18n = useI18n();
	const uid = $props.id();
	const triggerId = `pp-menu-trigger-${uid}`;
	const menuId = `pp-menu-${uid}`;
	let wrapperEl: HTMLDivElement | undefined = $state();
	let triggerEl: HTMLButtonElement | undefined = $state();
	let menuEl: HTMLUListElement | undefined = $state();

	function menuItems(): HTMLButtonElement[] {
		if (!menuEl) return [];
		return Array.from(
			menuEl.querySelectorAll<HTMLButtonElement>('[role="menuitem"]:not([disabled])')
		);
	}

	function close(restore = true) {
		open = false;
		if (restore) triggerEl?.focus();
	}

	function toggle() {
		open = !open;
		if (open) queueMicrotask(() => menuItems()[0]?.focus());
	}

	function choose(item: DropdownMenuItem) {
		if (item.disabled) return;
		open = false;
		onSelect?.(item);
		queueMicrotask(() => triggerEl?.focus());
	}

	function handleTriggerKeydown(event: KeyboardEvent) {
		if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
			event.preventDefault();
			open = true;
			queueMicrotask(() => {
				const list = menuItems();
				(list[event.key === 'ArrowUp' ? list.length - 1 : 0] ?? triggerEl)?.focus();
			});
		} else if (event.key === 'Escape' && open) {
			event.preventDefault();
			close();
		}
	}

	function handleMenuKeydown(event: KeyboardEvent) {
		const list = menuItems();
		if (list.length === 0) return;
		const index = list.indexOf(document.activeElement as HTMLButtonElement);
		if (event.key === 'ArrowDown') {
			event.preventDefault();
			list[(index + 1) % list.length]?.focus();
		} else if (event.key === 'ArrowUp') {
			event.preventDefault();
			list[(index - 1 + list.length) % list.length]?.focus();
		} else if (event.key === 'Home') {
			event.preventDefault();
			list[0]?.focus();
		} else if (event.key === 'End') {
			event.preventDefault();
			list[list.length - 1]?.focus();
		} else if (event.key === 'Escape') {
			event.preventDefault();
			event.stopPropagation();
			close();
		} else if (event.key === 'Tab') {
			open = false;
		}
	}

	function handleWindowPointerDown(event: PointerEvent) {
		if (!open) return;
		if (wrapperEl && event.target instanceof Node && !wrapperEl.contains(event.target)) {
			open = false;
		}
	}
</script>

<svelte:window onpointerdown={handleWindowPointerDown} />
<div class={cn('relative inline-flex', className)} bind:this={wrapperEl}>
	<button
		bind:this={triggerEl}
		id={triggerId}
		type="button"
		aria-haspopup="menu"
		aria-expanded={open ? 'true' : 'false'}
		aria-controls={open ? menuId : undefined}
		aria-label={trigger ? label : undefined}
		class="inline-flex h-11 w-11 items-center justify-center rounded-full text-white/70 transition duration-150 ease-out hover:bg-white/[0.07] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:ring-offset-2 focus-visible:ring-offset-ink-950 focus-visible:outline-none motion-reduce:transition-none"
		onclick={toggle}
		onkeydown={handleTriggerKeydown}
	>
		{#if trigger}
			{@render trigger()}
		{:else}
			<MoreHorizontal class="h-5 w-5" aria-hidden="true" />
		{/if}
		{#if !trigger}
			<span class="sr-only">{label}</span>
		{/if}
	</button>
	{#if open}
		<ul
			bind:this={menuEl}
			id={menuId}
			role="menu"
			aria-labelledby={triggerId}
			aria-label={i18n.t('ui.menuLabel')}
			class={cn(
				'absolute top-full z-50 mt-2 min-w-44 rounded-2xl border border-white/10 bg-ink-900 p-1 shadow-panel',
				align === 'end' ? 'right-0' : 'left-0'
			)}
			onkeydown={handleMenuKeydown}
		>
			{#each items as item (item.id)}
				<li role="none">
					<button
						type="button"
						role="menuitem"
						disabled={item.disabled}
						class={cn(
							'flex min-h-11 w-full items-center justify-between gap-2 rounded-xl px-3 text-left text-sm transition duration-150 ease-out focus-visible:bg-white/[0.08] focus-visible:outline-none disabled:opacity-40 motion-reduce:transition-none',
							item.danger
								? 'text-rose-200 hover:bg-rose-500/15'
								: 'text-white/80 hover:bg-white/[0.06]'
						)}
						onclick={() => choose(item)}
					>
						<span>{item.label}</span>
						{#if item.hint}
							<span class="text-[11px] text-white/40">{item.hint}</span>
						{/if}
					</button>
				</li>
			{/each}
		</ul>
	{/if}
</div>
