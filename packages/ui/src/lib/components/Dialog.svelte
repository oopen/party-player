<script lang="ts">
	import type { Snippet } from 'svelte';
	import { X } from '@lucide/svelte';
	import { activateFocusTrap } from '../a11y';
	import { cn } from '../utils';
	import { useI18n } from '../i18n/svelte.svelte';
	import IconButton from './IconButton.svelte';

	/*
	 * CSP decision (FR-002): bits-ui 2.24.4 was evaluated for the headless primitives. Its
	 * floating/portal positioning and CSS-variable driven aesthetics emit inline style
	 * attributes and style properties that conflict with our strict `style-src 'self'`
	 * policy (inline styles are not allowed). This wrapper therefore uses a
	 * native-dialog-equivalent focus trap/restore implementation with no inline styles,
	 * keeping the same component API so app call sites are unaffected.
	 */
	type Props = {
		open?: boolean;
		title?: string;
		description?: string;
		ariaLabel?: string;
		size?: 'sm' | 'md' | 'lg';
		variant?: 'dialog' | 'sheet';
		showClose?: boolean;
		closeLabel?: string;
		initialFocusSelector?: string;
		class?: string;
		/** Stacking layer for the overlay wrapper (defaults to the standard modal layer). */
		layerClass?: string;
		children?: Snippet;
		footer?: Snippet;
		onClose?: () => void;
	};

	let {
		open = $bindable(false),
		title,
		description,
		ariaLabel,
		size = 'md',
		variant = 'dialog',
		showClose = true,
		closeLabel,
		initialFocusSelector,
		class: className = '',
		layerClass = 'z-[60]',
		children,
		footer,
		onClose
	}: Props = $props();

	const i18n = useI18n();
	const uid = $props.id();
	const titleId = `pp-dialog-title-${uid}`;
	const descriptionId = `pp-dialog-description-${uid}`;
	const resolvedCloseLabel = $derived(closeLabel ?? i18n.t('a11y.closeDialog'));

	let panelEl: HTMLDivElement | undefined = $state();

	const sizes = {
		sm: 'max-w-sm',
		md: 'max-w-lg',
		lg: 'max-w-2xl'
	} as const;

	function close() {
		open = false;
		onClose?.();
	}

	$effect(() => {
		if (!open || !panelEl) return;
		const panel = panelEl;
		const initial = initialFocusSelector
			? panel.querySelector<HTMLElement>(initialFocusSelector)
			: panel.querySelector<HTMLElement>('[data-autofocus]');
		const cleanup = activateFocusTrap(panel, {
			onEscape: close,
			initialFocus: initial,
			restoreFocus: true,
			lockScroll: true
		});
		return cleanup;
	});
</script>

{#if open}
	<div
		class={cn(
			'fixed inset-0 flex',
			layerClass,
			variant === 'sheet' ? 'items-end justify-center' : 'items-center justify-center p-4'
		)}
	>
		<div
			class="absolute inset-0 bg-black/70"
			role="presentation"
			aria-hidden="true"
			onclick={close}
		></div>
		<div
			bind:this={panelEl}
			role="dialog"
			aria-modal="true"
			aria-labelledby={title ? titleId : undefined}
			aria-label={!title ? ariaLabel : undefined}
			aria-describedby={description ? descriptionId : undefined}
			tabindex="-1"
			class={cn(
				'relative flex w-full flex-col overflow-y-auto border border-white/10 bg-ink-900 text-white shadow-panel outline-none',
				variant === 'sheet'
					? 'pp-safe-bottom max-h-[calc(100dvh-var(--pp-safe-top))] rounded-t-3xl sm:max-w-2xl'
					: cn('max-h-[calc(100dvh-2rem)] rounded-3xl', sizes[size]),
				className
			)}
		>
			{#if title || showClose}
				<header class="flex items-start justify-between gap-3 px-5 pt-4">
					<div class="min-w-0">
						{#if title}
							<h2 id={titleId} class="text-lg font-semibold text-white">{title}</h2>
						{/if}
						{#if description}
							<p id={descriptionId} class="mt-1 text-sm text-white/60">{description}</p>
						{/if}
					</div>
					{#if showClose}
						<IconButton label={resolvedCloseLabel} size="sm" onclick={close}>
							<X class="h-4 w-4" aria-hidden="true" />
						</IconButton>
					{/if}
				</header>
			{/if}
			<div class="min-h-0 flex-1 px-5 py-4">
				{@render children?.()}
			</div>
			{#if footer}
				<footer class="flex flex-wrap items-center justify-end gap-2 px-5 pt-1 pb-5">
					{@render footer()}
				</footer>
			{/if}
		</div>
	</div>
{/if}
