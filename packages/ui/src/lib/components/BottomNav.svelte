<script lang="ts">
	import { ListMusic, Search, Users } from '@lucide/svelte';
	import { useI18n } from '../i18n/svelte.svelte';
	import { cn } from '../utils';
	import type { BottomNavItem } from '../types';

	type Props = {
		items: BottomNavItem[];
		value?: string;
		label?: string;
		class?: string;
		onSelect?: (id: string) => void;
	};

	let { items, value = $bindable(''), label, class: className = '', onSelect }: Props = $props();

	const i18n = useI18n();
	let listEl: HTMLDivElement | undefined = $state();
	const resolvedLabel = $derived(label ?? i18n.t('ui.tabsLabel'));
	const selected = $derived(items.some((item) => item.id === value) ? value : (items[0]?.id ?? ''));

	function select(id: string, focus = false) {
		value = id;
		onSelect?.(id);
		if (focus) {
			const buttons = listEl?.querySelectorAll<HTMLButtonElement>('button[data-nav-item]');
			const index = items.findIndex((item) => item.id === id);
			buttons?.[index]?.focus();
		}
	}

	function handleKeydown(event: KeyboardEvent, currentId: string) {
		if (items.length === 0) return;
		const current = items.findIndex((item) => item.id === currentId);
		let next = current;
		if (event.key === 'ArrowRight') next = (current + 1) % items.length;
		else if (event.key === 'ArrowLeft') next = (current - 1 + items.length) % items.length;
		else if (event.key === 'Home') next = 0;
		else if (event.key === 'End') next = items.length - 1;
		else return;
		event.preventDefault();
		const target = items[next];
		if (target) select(target.id, true);
	}
</script>

<nav
	class={cn(
		'pp-safe-bottom pp-safe-x sticky bottom-0 z-[40] border-t border-white/[0.07] bg-ink-950/95',
		className
	)}
	aria-label={resolvedLabel}
>
	<div bind:this={listEl} class="mx-auto flex max-w-xl items-stretch gap-1 pt-1.5">
		{#each items as item (item.id)}
			{@const active = selected === item.id}
			<button
				type="button"
				data-nav-item={item.id}
				aria-current={active ? 'page' : undefined}
				tabindex={active ? 0 : -1}
				class={cn(
					'flex min-h-12 flex-1 flex-col items-center justify-center gap-1 rounded-2xl px-2 py-1.5 text-[11px] font-semibold transition duration-150 ease-out focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none motion-reduce:transition-none',
					active
						? 'bg-white/[0.09] text-white'
						: 'text-white/50 hover:bg-white/[0.05] hover:text-white/80'
				)}
				onclick={() => select(item.id)}
				onkeydown={(event) => handleKeydown(event, item.id)}
			>
				<span class="relative inline-flex items-center justify-center">
					{#if item.icon === 'search'}
						<Search class="h-5 w-5" aria-hidden="true" />
					{:else if item.icon === 'queue'}
						<ListMusic class="h-5 w-5" aria-hidden="true" />
					{:else if item.icon === 'room'}
						<Users class="h-5 w-5" aria-hidden="true" />
					{/if}
					{#if item.badge != null && item.badge !== '' && item.badge !== 0 && item.badge !== '0'}
						<span
							class="absolute -top-2 -right-3 min-w-4 rounded-full bg-fuchsia-500 px-1 text-center text-[9px] leading-4 font-bold text-white"
						>
							{item.badge}
						</span>
					{/if}
				</span>
				<span>{item.label}</span>
			</button>
		{/each}
	</div>
</nav>
