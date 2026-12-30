<script lang="ts">
	import { Search, X } from '@lucide/svelte';
	import Badge from './Badge.svelte';
	import { cn } from '../utils';
	import { useI18n } from '../i18n/svelte.svelte';
	import type { SearchFieldSuggestion } from '../types';
	import IconButton from './IconButton.svelte';
	import Spinner from './Spinner.svelte';

	type Props = {
		value?: string;
		label: string;
		placeholder?: string;
		clearLabel?: string;
		suggestionsLabel?: string;
		submitLabel?: string;
		loading?: boolean;
		showSubmit?: boolean;
		hideLabel?: boolean;
		disabled?: boolean;
		suggestions?: SearchFieldSuggestion[];
		open?: boolean;
		activeIndex?: number;
		class?: string;
		onInput?: (value: string) => void;
		onSubmit?: (value: string) => void;
		onSelect?: (suggestion: SearchFieldSuggestion, index: number) => void;
		onClear?: () => void;
		onKeydown?: (event: KeyboardEvent) => void;
	};

	let {
		value = $bindable(''),
		label,
		placeholder,
		clearLabel,
		suggestionsLabel,
		submitLabel,
		loading = false,
		showSubmit = false,
		hideLabel = false,
		disabled = false,
		suggestions = [],
		open = $bindable(false),
		activeIndex = $bindable(-1),
		class: className = '',
		onInput,
		onSubmit,
		onSelect,
		onClear,
		onKeydown
	}: Props = $props();

	const i18n = useI18n();
	const uid = $props.id();
	const inputId = `pp-search-${uid}`;
	const listboxId = `${inputId}-listbox`;
	const showList = $derived(open && suggestions.length > 0 && !disabled);
	const resolvedPlaceholder = $derived(placeholder ?? i18n.t('ui.searchPlaceholder'));
	const resolvedClear = $derived(clearLabel ?? i18n.t('ui.clearSearch'));
	const resolvedSuggestionsLabel = $derived(suggestionsLabel ?? i18n.t('ui.suggestions'));
	const resolvedSubmit = $derived(submitLabel ?? i18n.t('ui.searchSubmit'));

	let wrapperEl: HTMLDivElement | undefined = $state();
	let inputEl: HTMLInputElement | undefined = $state();

	function optionId(index: number): string {
		return `${inputId}-option-${index}`;
	}

	function handleInput(event: Event) {
		const next = (event.currentTarget as HTMLInputElement).value;
		value = next;
		activeIndex = -1;
		open = true;
		onInput?.(next);
	}

	function submit() {
		if (disabled || loading) return;
		open = false;
		activeIndex = -1;
		onSubmit?.(value);
	}

	function select(index: number) {
		const suggestion = suggestions[index];
		if (!suggestion) return;
		open = false;
		activeIndex = -1;
		onSelect?.(suggestion, index);
	}

	function clear() {
		value = '';
		open = false;
		activeIndex = -1;
		onInput?.('');
		onClear?.();
		inputEl?.focus();
	}

	function handleKeydown(event: KeyboardEvent) {
		onKeydown?.(event);
		if (event.defaultPrevented) return;
		if (event.key === 'ArrowDown') {
			if (suggestions.length === 0) return;
			event.preventDefault();
			open = true;
			activeIndex = activeIndex < 0 || activeIndex >= suggestions.length - 1 ? 0 : activeIndex + 1;
		} else if (event.key === 'ArrowUp') {
			if (suggestions.length === 0) return;
			event.preventDefault();
			open = true;
			activeIndex = activeIndex <= 0 ? suggestions.length - 1 : activeIndex - 1;
		} else if (event.key === 'Enter') {
			if (showList && activeIndex >= 0 && activeIndex < suggestions.length) {
				event.preventDefault();
				select(activeIndex);
			} else if (!showSubmit) {
				event.preventDefault();
				submit();
			}
		} else if (event.key === 'Escape') {
			if (showList) {
				event.preventDefault();
				open = false;
				activeIndex = -1;
			}
		}
	}

	function handleFocusOut(event: FocusEvent) {
		const next = event.relatedTarget;
		if (!wrapperEl || !(next instanceof Node) || !wrapperEl.contains(next)) {
			open = false;
			activeIndex = -1;
		}
	}
</script>

<div
	class={cn('relative flex w-full items-center gap-2', className)}
	role="search"
	bind:this={wrapperEl}
>
	<div class="relative min-w-0 flex-1">
		<label
			for={inputId}
			class={cn(
				'mb-1 block text-[11px] font-semibold tracking-[0.16em] text-white/50 uppercase',
				hideLabel && 'sr-only'
			)}
		>
			{label}
		</label>
		<div class="relative">
			<span class="pointer-events-none absolute top-1/2 left-3.5 -translate-y-1/2 text-white/40">
				<Search class="h-4 w-4" aria-hidden="true" />
			</span>
			<input
				bind:this={inputEl}
				id={inputId}
				bind:value
				type="search"
				role="combobox"
				autocomplete="off"
				enterkeyhint="search"
				placeholder={resolvedPlaceholder}
				{disabled}
				aria-expanded={showList ? 'true' : 'false'}
				aria-controls={listboxId}
				aria-autocomplete="list"
				aria-activedescendant={showList && activeIndex >= 0 ? optionId(activeIndex) : undefined}
				class="min-h-11 w-full rounded-2xl border border-white/10 bg-black/25 py-2.5 pr-11 pl-10 text-sm text-white transition outline-none placeholder:text-white/30 focus:border-fuchsia-400/60 focus:ring-2 focus:ring-fuchsia-400/20 disabled:opacity-50 motion-reduce:transition-none"
				oninput={handleInput}
				onkeydown={handleKeydown}
				onfocusout={handleFocusOut}
			/>
			{#if loading}
				<span class="absolute top-1/2 right-3 -translate-y-1/2">
					<Spinner size="sm" label="" />
				</span>
			{:else if value}
				<span class="absolute top-1/2 right-1 -translate-y-1/2">
					<IconButton label={resolvedClear} size="sm" onclick={clear} {disabled}>
						<X class="h-4 w-4" aria-hidden="true" />
					</IconButton>
				</span>
			{/if}
		</div>
		{#if showList}
			<ul
				id={listboxId}
				role="listbox"
				aria-label={resolvedSuggestionsLabel}
				class="absolute top-full right-0 left-0 z-40 mt-2 max-h-72 overflow-y-auto rounded-2xl border border-white/10 bg-ink-900 p-1 shadow-panel"
			>
				{#each suggestions as suggestion, index (suggestion.id)}
					<li
						id={optionId(index)}
						role="option"
						aria-selected={index === activeIndex ? 'true' : 'false'}
						class={cn(
							'flex min-h-11 cursor-pointer items-center gap-2 rounded-xl px-3 py-2 text-sm',
							index === activeIndex
								? 'bg-fuchsia-500/20 text-white'
								: 'text-white/80 hover:bg-white/[0.06]'
						)}
						onpointerdown={(event) => {
							event.preventDefault();
						}}
						onclick={() => select(index)}
					>
						<span class="min-w-0 flex-1 truncate">{suggestion.label}</span>
						{#if suggestion.kind === 'artist'}
							<span class="text-[11px] tracking-wide text-white/40 uppercase">
								{i18n.t('ui.suggestionArtist')}
							</span>
						{/if}
						{#if suggestion.local}
							<Badge tone="emerald">{i18n.t('badges.local')}</Badge>
						{/if}
						{#if suggestion.cached}
							<Badge tone="sky">{i18n.t('badges.cached')}</Badge>
						{/if}
					</li>
				{/each}
			</ul>
		{/if}
	</div>
	{#if showSubmit}
		<button
			type="button"
			class="bg-accent-gradient mt-[1.35rem] inline-flex min-h-11 shrink-0 items-center justify-center rounded-full px-4 text-sm font-semibold text-white shadow-accent transition duration-150 ease-out hover:brightness-110 focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:ring-offset-2 focus-visible:ring-offset-ink-950 focus-visible:outline-none disabled:pointer-events-none disabled:opacity-40 motion-reduce:transition-none"
			disabled={disabled || loading}
			onclick={submit}
		>
			{loading ? i18n.t('ui.searchingSubmit') : resolvedSubmit}
		</button>
	{/if}
</div>
