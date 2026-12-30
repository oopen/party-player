<script lang="ts">
	import { useI18n } from '../i18n/svelte.svelte';
	import { cn, avatarGradientClass, initials } from '../utils';

	type Props = {
		name: string;
		size?: 'sm' | 'md' | 'lg' | 'xl';
		online?: boolean | null;
		showStatus?: boolean;
		statusLabel?: string;
		label?: string;
		class?: string;
	};

	let {
		name,
		size = 'md',
		online = null,
		showStatus = false,
		statusLabel,
		label,
		class: className = ''
	}: Props = $props();

	const i18n = useI18n();
	const displayName = $derived(name?.trim() || i18n.t('common.guest'));
	const sizes = {
		sm: 'h-8 w-8 text-[11px]',
		md: 'h-10 w-10 text-xs',
		lg: 'h-12 w-12 text-sm',
		xl: 'h-16 w-16 text-lg'
	} as const;
</script>

<span
	class={cn('relative inline-flex shrink-0 items-center justify-center', className)}
	role={label ? 'img' : undefined}
	aria-label={label}
	aria-hidden={label ? undefined : 'true'}
>
	<span
		class={cn(
			'inline-flex items-center justify-center rounded-full font-semibold text-white shadow-inner',
			sizes[size],
			avatarGradientClass(displayName)
		)}
	>
		{initials(displayName)}
	</span>
	{#if showStatus}
		<span
			class={cn(
				'absolute right-0 bottom-0 block h-3 w-3 rounded-full border-2 border-ink-950',
				online ? 'bg-emerald-400' : 'bg-white/30'
			)}
			aria-hidden="true"
		></span>
		{#if statusLabel}
			<span class="sr-only">{statusLabel}</span>
		{/if}
	{/if}
</span>
