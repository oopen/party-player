<script lang="ts">
	import { tick } from 'svelte';
	import { fade, fly } from 'svelte/transition';
	import { cubicOut } from 'svelte/easing';
	import {
		Check,
		LoaderCircle,
		Plus,
		Search,
		X
	} from '@lucide/svelte';
	import {
		errorMessage,
		formatDuration,
		hostAddTrack,
		searchMusicPage,
		searchMusicSuggestions,
		type MusicSearchResult,
		type PartySnapshot
	} from '../api';
	import { EYEBROW, buttonClass, initials } from '../ui';
	import { toasts } from '../toast.svelte';

	interface Props {
		open: boolean;
		localUrl: string | null;
		onclose: () => void;
		onadded: (snapshot: PartySnapshot) => void;
	}

	let { open, localUrl, onclose, onadded }: Props = $props();

	const reducedMotion =
		typeof window !== 'undefined' &&
		typeof window.matchMedia === 'function' &&
		window.matchMedia('(prefers-reduced-motion: reduce)').matches;

	let panelEl = $state<HTMLElement | null>(null);
	let inputEl = $state<HTMLInputElement | null>(null);
	let query = $state('');
	let results = $state<MusicSearchResult[]>([]);
	let nextCursor = $state<string | null>(null);
	let suggestions = $state<string[]>([]);
	let activeSuggestion = $state(-1);
	let searching = $state(false);
	let loadingMore = $state(false);
	let addingKey = $state<string | null>(null);
	let addedKeys = $state<Set<string>>(new Set());
	let searched = $state(false);
	let error = $state<string | null>(null);
	let suggestTimer: ReturnType<typeof setTimeout> | undefined;
	let suggestSeq = 0;
	let searchSeq = 0;
	let wasOpen = false;

	$effect(() => {
		if (open && !wasOpen) {
			wasOpen = true;
			void tick().then(() => inputEl?.focus());
		} else if (!open && wasOpen) {
			wasOpen = false;
			suggestions = [];
			activeSuggestion = -1;
			if (suggestTimer) clearTimeout(suggestTimer);
		}
	});

	$effect(() => {
		if (!open) return;
		const previous = document.body.style.overflow;
		document.body.style.overflow = 'hidden';
		return () => {
			document.body.style.overflow = previous;
		};
	});

	function thumbSrc(item: MusicSearchResult): string | null {
		if (!localUrl) return null;
		return `${localUrl.replace(/\/+$/, '')}/api/thumbnail/${encodeURIComponent(item.provider)}/${encodeURIComponent(item.source_id)}`;
	}

	function handleKeydown(event: KeyboardEvent) {
		if (!open) return;
		if (event.key === 'Escape') {
			event.preventDefault();
			onclose();
		}
	}

	function onInput() {
		const trimmed = query.trim();
		if (suggestTimer) clearTimeout(suggestTimer);
		if (trimmed.length < 2) {
			suggestions = [];
			activeSuggestion = -1;
			return;
		}
		suggestTimer = setTimeout(() => void loadSuggestions(trimmed), 180);
	}

	async function loadSuggestions(value: string) {
		const seq = ++suggestSeq;
		try {
			const found = await searchMusicSuggestions(value);
			if (seq !== suggestSeq || query.trim() !== value) return;
			suggestions = found.slice(0, 8);
			activeSuggestion = -1;
		} catch {
			if (seq === suggestSeq) suggestions = [];
		}
	}

	function onInputKeydown(event: KeyboardEvent) {
		if (suggestions.length === 0) return;
		if (event.key === 'ArrowDown') {
			event.preventDefault();
			activeSuggestion = (activeSuggestion + 1) % suggestions.length;
		} else if (event.key === 'ArrowUp') {
			event.preventDefault();
			activeSuggestion = activeSuggestion <= 0 ? suggestions.length - 1 : activeSuggestion - 1;
		} else if (event.key === 'Enter' && activeSuggestion >= 0) {
			event.preventDefault();
			query = suggestions[activeSuggestion];
			suggestions = [];
			activeSuggestion = -1;
			void runSearch();
		} else if (event.key === 'Escape') {
			suggestions = [];
		}
	}

	function chooseSuggestion(value: string) {
		query = value;
		suggestions = [];
		activeSuggestion = -1;
		void runSearch();
	}

	async function runSearch() {
		const trimmed = query.trim();
		if (!trimmed) return;
		const seq = ++searchSeq;
		searching = true;
		error = null;
		suggestions = [];
		try {
			const page = await searchMusicPage(trimmed, null, 12);
			if (seq !== searchSeq) return;
			results = page.results;
			nextCursor = page.next_cursor;
			searched = true;
		} catch (err) {
			if (seq !== searchSeq) return;
			error = errorMessage(err);
			results = [];
			nextCursor = null;
			searched = true;
		} finally {
			if (seq === searchSeq) searching = false;
		}
	}

	async function loadMore() {
		if (loadingMore || searching || !nextCursor || !query.trim()) return;
		const seq = searchSeq;
		loadingMore = true;
		try {
			const page = await searchMusicPage(query.trim(), nextCursor, 12);
			if (seq !== searchSeq) return;
			results = [...results, ...page.results];
			nextCursor = page.next_cursor;
		} catch {
			// Keep cursor so the next scroll retries.
		} finally {
			loadingMore = false;
		}
	}

	function onScroll(event: Event) {
		const node = event.currentTarget as HTMLElement;
		if (node.scrollHeight - node.scrollTop - node.clientHeight < 180) {
			void loadMore();
		}
	}

	async function addTrack(item: MusicSearchResult) {
		const key = `${item.provider}:${item.source_id}`;
		if (addingKey) return;
		addingKey = key;
		try {
			const snapshot = await hostAddTrack(item.provider, item.source_id, item.title);
			onadded(snapshot);
			addedKeys = new Set([...addedKeys, key]);
			toasts.success('Added to the queue', item.title);
		} catch (err) {
			toasts.error("Couldn't add that track", err);
		} finally {
			addingKey = null;
		}
	}
</script>

<svelte:window onkeydown={handleKeydown} />

{#if open}
	<div class="fixed inset-0 z-50">
		<button
			type="button"
			class="absolute inset-0 h-full w-full cursor-default bg-black/70"
			onclick={onclose}
			aria-label="Close search"
			tabindex="-1"
			transition:fade={{ duration: reducedMotion ? 0 : 150 }}
		></button>

		<div
			bind:this={panelEl}
			role="dialog"
			aria-modal="true"
			aria-labelledby="music-search-title"
			tabindex="-1"
			class="absolute inset-y-0 right-0 flex w-full max-w-[560px] flex-col overflow-hidden border-l border-white/[0.08] bg-[#0c0a14] shadow-[-40px_0_90px_-30px_rgba(0,0,0,0.9)] outline-none sm:rounded-l-[30px]"
			transition:fly={{
				x: reducedMotion ? 0 : 48,
				duration: reducedMotion ? 0 : 260,
				easing: cubicOut,
				opacity: 0.35
			}}
		>
			<header class="flex items-center justify-between gap-3 border-b border-white/[0.06] px-6 pt-6 pb-5 sm:px-7">
				<div>
					<p class={EYEBROW}>Host queue</p>
					<h2 id="music-search-title" class="mt-1 text-2xl font-extrabold tracking-tight text-white">
						Add music
					</h2>
				</div>
				<button
					type="button"
					class={buttonClass('secondary', 'icon')}
					onclick={onclose}
					aria-label="Close search"
					title="Close"
				>
					<X class="h-[18px] w-[18px]" />
				</button>
			</header>

			<div class="relative px-6 pt-4 sm:px-7">
				<form
					class="flex gap-2"
					onsubmit={(event) => {
						event.preventDefault();
						void runSearch();
					}}
				>
					<div class="relative min-w-0 flex-1">
						<Search class="pointer-events-none absolute top-1/2 left-3.5 h-4 w-4 -translate-y-1/2 text-white/35" />
						<input
							bind:this={inputEl}
							bind:value={query}
							type="search"
							maxlength="200"
							placeholder="Song, artist or vibe"
							autocomplete="off"
							spellcheck="false"
							role="combobox"
							aria-label="Search music"
							aria-autocomplete="list"
							aria-controls="music-search-suggestions"
							aria-expanded={suggestions.length > 0}
							oninput={onInput}
							onkeydown={onInputKeydown}
							class="h-12 w-full rounded-2xl border border-white/10 bg-white/[0.05] pr-4 pl-10 text-sm text-white placeholder:text-white/35 focus:border-fuchsia-300/50 focus:ring-2 focus:ring-fuchsia-400/25 focus:outline-none"
						/>
					</div>
					<button type="submit" class={buttonClass('primary', 'md')} disabled={searching}>
						{#if searching}
							<LoaderCircle class="h-4 w-4 animate-spin" />
						{:else}
							<Search class="h-4 w-4" />
						{/if}
						Search
					</button>
				</form>

				{#if suggestions.length > 0}
					<ul
						id="music-search-suggestions"
						class="absolute inset-x-6 z-20 mt-2 overflow-hidden rounded-2xl border border-white/10 bg-[#15111f] p-1.5 shadow-2xl sm:inset-x-7"
						role="listbox"
					>
						{#each suggestions as suggestion, index (suggestion)}
							<li role="option" aria-selected={index === activeSuggestion}>
								<button
									type="button"
									class="flex w-full items-center gap-2.5 rounded-xl px-3 py-2.5 text-left text-sm text-white/85 transition {index ===
									activeSuggestion
										? 'bg-white/[0.09]'
										: 'hover:bg-white/[0.06]'}"
									onmousedown={(event) => {
										event.preventDefault();
										chooseSuggestion(suggestion);
									}}
								>
									<Search class="h-3.5 w-3.5 shrink-0 text-white/35" />
									<span class="truncate">{suggestion}</span>
								</button>
							</li>
						{/each}
					</ul>
				{/if}
			</div>

			<div class="mt-3 flex-1 overflow-y-auto px-6 pb-8 sm:px-7" onscroll={onScroll}>
				{#if error}
					<p class="rounded-2xl border border-rose-400/20 bg-rose-500/[0.08] px-4 py-3 text-sm text-rose-100/85">
						{error}
					</p>
				{/if}

				{#if searching && results.length === 0}
					<div class="space-y-2.5" aria-label="Searching">
						{#each [0, 1, 2, 3] as index (index)}
							<div class="flex items-center gap-3 rounded-2xl border border-white/[0.05] bg-white/[0.025] p-2.5">
								<div class="skeleton h-16 w-16 shrink-0 rounded-xl"></div>
								<div class="min-w-0 flex-1 space-y-2">
									<div class="skeleton h-4 w-3/4 rounded-full"></div>
									<div class="skeleton h-3 w-1/2 rounded-full"></div>
								</div>
							</div>
						{/each}
					</div>
				{:else if searched && results.length === 0 && !error}
					<div class="rounded-2xl border border-dashed border-white/10 px-4 py-10 text-center">
						<p class="text-sm font-semibold text-white/75">No results</p>
						<p class="mt-1 text-xs text-white/40">Try an artist name, a song title or a different vibe.</p>
					</div>
				{:else if !searched}
					<div class="rounded-2xl border border-dashed border-white/10 px-4 py-10 text-center">
						<span class="mx-auto flex h-12 w-12 items-center justify-center rounded-2xl bg-white/[0.04] text-fuchsia-200">
							<Search class="h-5 w-5" />
						</span>
						<p class="mt-3 text-sm font-semibold text-white/80">Search YouTube and SoundCloud</p>
						<p class="mt-1 text-xs leading-relaxed text-white/40">
							Suggestions appear as you type. Results include artwork and load more as you scroll.
						</p>
					</div>
				{:else}
					<ul class="space-y-2">
						{#each results as item (item.provider + ':' + item.source_id)}
							<li class="flex items-center gap-3 rounded-2xl border border-white/[0.05] bg-white/[0.03] p-2.5 transition hover:border-white/[0.09] hover:bg-white/[0.05]">
								<div class="relative flex h-16 w-16 shrink-0 items-center justify-center overflow-hidden rounded-xl bg-gradient-to-br from-violet-600/50 to-fuchsia-600/40 text-sm font-bold text-white/80">
									<span>{initials(item.title)}</span>
									{#if thumbSrc(item)}
										<img
											src={thumbSrc(item)}
											alt=""
											loading="lazy"
											decoding="async"
											class="absolute inset-0 h-full w-full object-cover"
											onerror={(event) => {
												(event.currentTarget as HTMLImageElement).style.display = 'none';
											}}
										/>
									{/if}
								</div>
								<div class="min-w-0 flex-1">
									<p class="line-clamp-2 text-sm leading-snug font-semibold text-white/95" title={item.title}>
										{item.title}
									</p>
									<p class="mt-1 truncate text-xs text-white/45">
										<span class="font-semibold text-white/60">
											{item.provider === 'soundcloud' ? 'SoundCloud' : 'YouTube'}
										</span>
										{#if item.author} · {item.author}{/if}
										{#if item.duration_secs != null} · {formatDuration(item.duration_secs)}{/if}
									</p>
								</div>
								<button
									type="button"
									class={buttonClass(
										addedKeys.has(item.provider + ':' + item.source_id) ? 'success' : 'secondary',
										'sm'
									)}
									disabled={addingKey === item.provider + ':' + item.source_id}
									onclick={() => void addTrack(item)}
								>
									{#if addingKey === item.provider + ':' + item.source_id}
										<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
									{:else if addedKeys.has(item.provider + ':' + item.source_id)}
										<Check class="h-3.5 w-3.5" />
										Added
									{:else}
										<Plus class="h-3.5 w-3.5" />
										Add
									{/if}
								</button>
							</li>
						{/each}
					</ul>
					{#if nextCursor}
						<div class="mt-4 flex justify-center">
							<button
								type="button"
								class={buttonClass('secondary', 'sm')}
								disabled={loadingMore}
								onclick={() => void loadMore()}
							>
								{#if loadingMore}
									<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
								{/if}
								{loadingMore ? 'Loading…' : 'Load more'}
							</button>
						</div>
					{/if}
				{/if}
			</div>
		</div>
	</div>
{/if}
