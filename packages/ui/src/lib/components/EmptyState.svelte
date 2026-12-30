<script lang="ts">
	import type { Snippet } from 'svelte';
	import { cn } from '../utils';

	type Props = {
		title: string;
		description?: string;
		class?: string;
		icon?: Snippet;
		action?: Snippet;
	};

	let { title, description, class: className = '', icon, action }: Props = $props();
</script>

<div class={cn('flex flex-col items-center justify-center gap-2 px-4 py-8 text-center', className)}>
	{#if icon}
		<div class="text-white/40">{@render icon()}</div>
	{/if}
	<h3 class="text-base font-semibold text-white">{title}</h3>
	{#if description}
		<p class="max-w-sm text-sm text-white/55">{description}</p>
	{/if}
	{#if action}
		<div class="mt-2">{@render action()}</div>
	{/if}
</div>
