<script lang="ts">
	import type { Snippet } from 'svelte';
	import type { TabItem } from '../types';
	import { cn } from '../utils';

	type Props = {
		tabs: TabItem[];
		value?: string;
		label: string;
		class?: string;
		onChange?: (id: string) => void;
		children?: Snippet<[string]>;
	};

	let {
		tabs,
		value = $bindable(''),
		label,
		class: className = '',
		onChange,
		children
	}: Props = $props();

	const uid = $props.id();
	let listEl: HTMLDivElement | undefined = $state();

	const firstEnabled = $derived(tabs.find((tab) => !tab.disabled)?.id ?? '');
	const selected = $derived(
		tabs.some((tab) => tab.id === value && !tab.disabled) ? value : firstEnabled
	);

	function select(id: string, focus = false) {
		const tab = tabs.find((item) => item.id === id);
		if (!tab || tab.disabled) return;
		value = id;
		onChange?.(id);
		if (focus) {
			const buttons = listEl?.querySelectorAll<HTMLButtonElement>('[role="tab"]');
			const index = tabs.findIndex((item) => item.id === id);
			buttons?.[index]?.focus();
		}
	}

	function handleKeydown(event: KeyboardEvent, currentId: string) {
		const enabled = tabs.filter((tab) => !tab.disabled);
		if (enabled.length === 0) return;
		const current = enabled.findIndex((tab) => tab.id === currentId);
		let nextIndex = current;
		if (event.key === 'ArrowRight') nextIndex = (current + 1) % enabled.length;
		else if (event.key === 'ArrowLeft') nextIndex = (current - 1 + enabled.length) % enabled.length;
		else if (event.key === 'Home') nextIndex = 0;
		else if (event.key === 'End') nextIndex = enabled.length - 1;
		else return;
		event.preventDefault();
		const next = enabled[nextIndex];
		if (next) select(next.id, true);
	}
</script>

<div class={cn('min-w-0', className)}>
	<div
		bind:this={listEl}
		role="tablist"
		aria-label={label}
		aria-orientation="horizontal"
		class="flex gap-1 rounded-full border border-white/10 bg-black/25 p-1"
	>
		{#each tabs as tab (tab.id)}
			<button
				id={`pp-tab-${uid}-${tab.id}`}
				type="button"
				role="tab"
				aria-selected={selected === tab.id ? 'true' : 'false'}
				aria-controls={children ? `pp-tabpanel-${uid}-${tab.id}` : undefined}
				tabindex={selected === tab.id ? 0 : -1}
				disabled={tab.disabled}
				class={cn(
					'inline-flex min-h-11 flex-1 items-center justify-center gap-1.5 rounded-full px-3 text-xs font-semibold transition duration-150 ease-out focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-40 motion-reduce:transition-none',
					selected === tab.id
						? 'bg-white/[0.1] text-white'
						: 'text-white/55 hover:bg-white/[0.05] hover:text-white/80'
				)}
				onclick={() => select(tab.id)}
				onkeydown={(event) => handleKeydown(event, tab.id)}
			>
				<span>{tab.label}</span>
				{#if tab.badge != null && tab.badge !== ''}
					<span class="rounded-full bg-fuchsia-500/25 px-1.5 py-0.5 text-[10px] text-fuchsia-100">
						{tab.badge}
					</span>
				{/if}
			</button>
		{/each}
	</div>
	{#if children && selected}
		<div
			id={`pp-tabpanel-${uid}-${selected}`}
			role="tabpanel"
			aria-labelledby={`pp-tab-${uid}-${selected}`}
			tabindex="0"
			class="mt-4 focus-visible:outline-none"
		>
			{@render children(selected)}
		</div>
	{/if}
</div>
