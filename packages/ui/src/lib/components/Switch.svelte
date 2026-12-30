<script lang="ts">
	import { cn } from '../utils';
	import { useI18n } from '../i18n/svelte.svelte';

	type Props = {
		checked?: boolean;
		label: string;
		hideLabel?: boolean;
		disabled?: boolean;
		class?: string;
		onChange?: (checked: boolean) => void;
	};

	let {
		checked = $bindable(false),
		label,
		hideLabel = false,
		disabled = false,
		class: className = '',
		onChange
	}: Props = $props();
	const i18n = useI18n();

	function toggle() {
		if (disabled) return;
		checked = !checked;
		onChange?.(checked);
	}
</script>

<button
	type="button"
	role="switch"
	aria-checked={checked ? 'true' : 'false'}
	aria-label={hideLabel ? label : undefined}
	title={i18n.t('ui.switchLabel', { label })}
	{disabled}
	class={cn(
		'inline-flex min-h-11 items-center gap-3 text-left text-sm text-white/85 focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:ring-offset-2 focus-visible:ring-offset-ink-950 focus-visible:outline-none disabled:opacity-40',
		className
	)}
	onclick={toggle}
>
	<span
		class={cn(
			'relative inline-flex h-6 w-11 shrink-0 items-center rounded-full border transition duration-150 ease-out motion-reduce:transition-none',
			checked ? 'border-fuchsia-400/50 bg-fuchsia-500/40' : 'border-white/10 bg-white/[0.08]'
		)}
		aria-hidden="true"
	>
		<span
			class={cn(
				'absolute top-0.5 h-4 w-4 rounded-full bg-white shadow transition duration-150 ease-out motion-reduce:transition-none',
				checked ? 'left-[1.375rem]' : 'left-0.5'
			)}
		></span>
	</span>
	<span class={cn(hideLabel && 'sr-only')}>{label}</span>
</button>
