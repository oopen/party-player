<script lang="ts">
	import { Search, UserRound, X } from '@lucide/svelte';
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
	let previewBase: string | null = $state(null);

	function optionId(index: number): string {
		return `${inputId}-option-${index}`;
	}

	function suggestionPreviewValue(suggestion: SearchFieldSuggestion): string {
		return suggestion.kind === 'artist'
			? (suggestion.artist ?? suggestion.label).trim()
			: suggestion.label;
	}

	function suggestionProviders(suggestion: SearchFieldSuggestion): string[] {
		const result: string[] = [];
		const seen = new Set<string>();
		const add = (value: unknown) => {
			if (typeof value !== 'string') return;
			const clean = value.trim();
			const key = clean.toLowerCase();
			if (!clean || seen.has(key)) return;
			seen.add(key);
			result.push(clean);
		};
		add(suggestion.provider);
		if (Array.isArray(suggestion.providers)) {
			for (const provider of suggestion.providers) add(provider);
		}
		return result;
	}

	function restorePreview() {
		if (previewBase !== null) {
			value = previewBase;
			previewBase = null;
		}
		activeIndex = -1;
	}

	function previewSuggestion(index: number) {
		const suggestion = suggestions[index];
		if (!suggestion) return;
		if (previewBase === null) previewBase = value;
		value = suggestionPreviewValue(suggestion);
		activeIndex = index;
		open = true;
	}

	function handleInput(event: Event) {
		const next = (event.currentTarget as HTMLInputElement).value;
		previewBase = null;
		value = next;
		activeIndex = -1;
		open = true;
		onInput?.(next);
	}

	function submit() {
		if (disabled || loading) return;
		previewBase = null;
		open = false;
		activeIndex = -1;
		onSubmit?.(value);
	}

	function select(index: number) {
		const suggestion = suggestions[index];
		if (!suggestion) return;
		previewBase = null;
		open = false;
		activeIndex = -1;
		onSelect?.(suggestion, index);
	}

	function clear() {
		previewBase = null;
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
			const nextIndex = activeIndex < 0 ? 0 : Math.min(suggestions.length - 1, activeIndex + 1);
			previewSuggestion(nextIndex);
		} else if (event.key === 'ArrowUp') {
			if (suggestions.length === 0 || !open) return;
			event.preventDefault();
			if (activeIndex <= 0) {
				restorePreview();
			} else {
				previewSuggestion(activeIndex - 1);
			}
		} else if (event.key === 'Enter') {
			if (showList && activeIndex >= 0 && activeIndex < suggestions.length) {
				event.preventDefault();
				select(activeIndex);
			} else if (!showSubmit) {
				event.preventDefault();
				submit();
			}
		} else if (event.key === 'Escape') {
			if (showList || previewBase !== null) {
				event.preventDefault();
				restorePreview();
				open = false;
			}
		}
	}

	function handleFocusOut(event: FocusEvent) {
		const next = event.relatedTarget;
		if (!wrapperEl || !(next instanceof Node) || !wrapperEl.contains(next)) {
			restorePreview();
			open = false;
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
				class="absolute top-full right-0 left-0 z-50 mt-2 max-h-[calc(100dvh-8rem)] overflow-y-auto overscroll-contain rounded-2xl border border-white/10 bg-[#15111f] p-1 shadow-[0_24px_60px_-20px_rgba(0,0,0,0.9)]"
			>
				{#each suggestions as suggestion, index (suggestion.id)}
					<li
						id={optionId(index)}
						role="option"
						aria-selected={index === activeIndex ? 'true' : 'false'}
						class={cn(
							'flex min-h-10 cursor-pointer items-center gap-2.5 rounded-xl px-2.5 py-1.5 text-sm transition-colors',
							index === activeIndex
								? 'bg-white/[0.09] text-white'
								: 'text-white/80 hover:bg-white/[0.06]'
						)}
						onpointerdown={(event) => {
							event.preventDefault();
						}}
						onclick={() => select(index)}
					>
						{#if suggestion.kind === 'artist'}
							<span
								class="flex h-7 w-7 shrink-0 items-center justify-center overflow-hidden rounded-xl border border-fuchsia-300/20 bg-fuchsia-500/10 text-fuchsia-100"
								aria-hidden="true"
							>
								{#if suggestion.iconUrl}
									<img src={suggestion.iconUrl} alt="" class="h-full w-full object-cover" />
								{:else}
									<UserRound class="h-4 w-4" />
								{/if}
							</span>
						{:else}
							<span
								class="flex h-7 w-7 shrink-0 items-center justify-center rounded-xl border border-white/[0.07] bg-white/[0.04] text-white/45"
								aria-hidden="true"
							>
								<Search class="h-3.5 w-3.5" />
							</span>
						{/if}
						<span class="min-w-0 flex-1">
							<span class="block truncate font-medium">{suggestion.label}</span>
							{#if suggestion.kind === 'artist'}
								<span
									class="mt-0.5 flex flex-wrap items-center gap-x-1.5 gap-y-0 text-[10.5px] text-white/45"
								>
									<span>{i18n.t('ui.suggestionArtist')}</span>
									{#each suggestionProviders(suggestion) as provider (provider.toLowerCase())}
										<span aria-hidden="true">·</span>
										<span class="capitalize">{provider}</span>
									{/each}
								</span>
							{/if}
						</span>
						{#if suggestion.kind === 'artist'}
							<span
								class="shrink-0 rounded-full border border-fuchsia-300/20 bg-fuchsia-500/10 px-2 py-0.5 text-[9.5px] font-bold tracking-wider text-fuchsia-100 uppercase"
							>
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
