<script lang="ts">
	import { LoaderCircle } from '@lucide/svelte';
	import { cn } from '../utils';
	import { useI18n } from '../i18n/svelte.svelte';

	type Props = {
		size?: 'sm' | 'md' | 'lg';
		label?: string;
		class?: string;
	};

	let { size = 'md', label, class: className = '' }: Props = $props();
	const i18n = useI18n();
	const accessibleLabel = $derived(label === undefined ? i18n.t('a11y.loading') : label);
	const sizes = { sm: 'h-4 w-4', md: 'h-5 w-5', lg: 'h-7 w-7' } as const;
</script>

<span
	class={cn('inline-flex items-center justify-center text-current', className)}
	role="status"
	aria-label={accessibleLabel || undefined}
>
	<LoaderCircle class={cn('pp-spin', sizes[size])} aria-hidden="true" />
</span>
