<script lang="ts">
	import {
		Check,
		LoaderCircle,
		PowerOff,
		Sparkles,
		TriangleExclamationPoint,
		X
	} from '@lucide/svelte';
	import { activateFocusTrap } from '@party-player/ui';
	import type { AutoDjMixMode, TransitionOption, TransitionOptions } from '../api';
	import { buttonClass } from '../ui';

	interface Props {
		options: TransitionOptions | null;
		loading: boolean;
		error: string | null;
		saving: string | null;
		onclose: () => void;
		onretry: () => void;
		onselect: (style: string | null) => void;
		autoDjEnabled?: boolean;
		autoDjBusy?: boolean;
		ontoggleautodj?: () => void;
		mixMode?: AutoDjMixMode;
		mixModeBusy?: boolean;
		onselectmixmode?: (mode: AutoDjMixMode) => void;
	}

	let {
		options,
		loading,
		error,
		saving,
		onclose,
		onretry,
		onselect,
		autoDjEnabled = true,
		autoDjBusy = false,
		ontoggleautodj,
		mixMode = 'balanced',
		mixModeBusy = false,
		onselectmixmode
	}: Props = $props();

	let closeBtnEl = $state<HTMLButtonElement | null>(null);
	let panelEl = $state<HTMLDivElement | null>(null);

	$effect(() => {
		if (!panelEl) return;
		return activateFocusTrap(panelEl, {
			onEscape: onclose,
			initialFocus: closeBtnEl,
			restoreFocus: false,
			lockScroll: true
		});
	});

	const MIX_MODES: readonly AutoDjMixMode[] = ['balanced', 'bold'];
	const autoSelected = $derived(Boolean(options && options.override_style == null));
	const busy = $derived(saving !== null);

	function styleLabel(style: string): string {
		switch (style) {
			case 'fade_out_in':
				return 'Fade out/in';
			case 'beat_aligned_fade':
				return 'Beat-aligned fade';
			case 'crossfade_bar_aligned':
				return 'Crossfade';
			case 'bass_swap_crossfade':
				return 'Bass-swap crossfade';
			case 'filter_sweep_crossfade':
				return 'Filter fade';
			case 'downbeat_cut':
				return 'Downbeat cut';
			case 'long_blend':
				return 'Long blend';
			case 'echo_out':
				return 'Echo out';
			case 'reverb_blend':
				return 'Reverb blend';
			case 'riser_build':
				return 'Riser build';
			default:
				return 'Fade out/in';
		}
	}

	function optionLabel(option: TransitionOption): string {
		return option.label?.trim() || styleLabel(option.style);
	}
</script>

<div class="fixed inset-0 z-[75] flex items-end justify-center sm:items-center sm:p-4">
	<button
		type="button"
		class="absolute inset-0 cursor-default bg-black/75"
		onclick={onclose}
		aria-label="Close transition options"
	></button>
	<div
		bind:this={panelEl}
		role="dialog"
		aria-modal="true"
		aria-labelledby="transition-sheet-title"
		tabindex="-1"
		class="relative flex max-h-[88dvh] w-full max-w-lg flex-col overflow-hidden rounded-t-[28px] border border-white/12 bg-[#0c0916] shadow-[0_45px_100px_-35px_rgba(0,0,0,0.98)] sm:max-h-[min(85dvh,720px)] sm:rounded-[28px]"
	>
		<div
			class="flex shrink-0 items-start justify-between gap-3 border-b border-white/[0.07] px-4 pt-3.5 pb-3 sm:px-6 sm:pt-5 sm:pb-4"
		>
			<div class="min-w-0">
				<div class="flex items-center gap-2">
					<span
						class="flex h-8 w-8 shrink-0 items-center justify-center rounded-xl border border-fuchsia-300/20 bg-fuchsia-500/10 text-fuchsia-100"
					>
						<Sparkles class="h-4 w-4" />
					</span>
					<h2
						id="transition-sheet-title"
						class="min-w-0 truncate text-base font-extrabold tracking-tight text-white sm:text-lg"
					>
						Transition mix
					</h2>
				</div>
				<p class="mt-1.5 text-xs leading-relaxed [overflow-wrap:anywhere] text-white/50">
					{#if options?.next_title}
						Next: <span class="font-semibold text-white/80">{options.next_title}</span>
					{:else}
						Choose how the current track mixes into the next one.
					{/if}
				</p>
			</div>
			<div class="flex shrink-0 items-center gap-1.5">
				{#if ontoggleautodj}
					<button
						type="button"
						class="inline-flex h-9 shrink-0 items-center gap-1 rounded-full border px-2.5 text-[11px] font-semibold transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-50 {autoDjEnabled
							? 'border-fuchsia-300/30 bg-fuchsia-500/[0.14] text-fuchsia-100 hover:border-fuchsia-300/45 hover:bg-fuchsia-500/20'
							: 'border-white/10 bg-white/[0.06] text-white/70 hover:bg-white/[0.12] hover:text-white'}"
						aria-pressed={autoDjEnabled}
						aria-label={autoDjEnabled ? 'Turn Auto-DJ off' : 'Turn Auto-DJ on'}
						title={autoDjEnabled
							? 'Auto-DJ is on — turn off for seeking and full tracks'
							: 'Auto-DJ is off — turn on for automatic mixes'}
						disabled={autoDjBusy}
						onclick={ontoggleautodj}
					>
						{#if autoDjBusy}
							<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
						{:else if autoDjEnabled}
							<Sparkles class="h-3.5 w-3.5" />
						{:else}
							<PowerOff class="h-3.5 w-3.5" />
						{/if}
						<span>Auto-DJ {autoDjEnabled ? 'On' : 'Off'}</span>
					</button>
				{/if}
				<button
					bind:this={closeBtnEl}
					type="button"
					class="flex h-9 w-9 shrink-0 items-center justify-center rounded-full border border-white/10 bg-white/[0.06] text-white/75 transition hover:bg-white/[0.12] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
					onclick={onclose}
					aria-label="Close transition options"
					title="Close (Escape)"
				>
					<X class="h-4 w-4" />
				</button>
			</div>
		</div>

		<div
			class="min-h-0 flex-1 overflow-y-auto overscroll-contain px-4 py-3 pb-[max(1rem,env(safe-area-inset-bottom))] sm:px-6 sm:py-4"
		>
			{#if loading && !options}
				<div class="flex items-center justify-center gap-2 py-10 text-sm text-white/60">
					<LoaderCircle class="h-4 w-4 animate-spin text-fuchsia-200" />
					Loading transition options…
				</div>
			{:else if error && !options}
				<div class="flex flex-col items-center justify-center gap-3 px-3 py-10 text-center">
					<span
						class="flex h-10 w-10 items-center justify-center rounded-2xl border border-rose-400/25 bg-rose-500/10 text-rose-200"
					>
						<TriangleExclamationPoint class="h-5 w-5" />
					</span>
					<p class="text-sm font-semibold text-white/85">Couldn't load transition options</p>
					<p class="max-w-[280px] text-xs leading-relaxed [overflow-wrap:anywhere] text-white/50">
						{error}
					</p>
					<button type="button" class={buttonClass('secondary', 'sm')} onclick={onretry}>
						Retry
					</button>
				</div>
			{:else if options}
				{#if options.failure_reason}
					<div
						class="mb-3 flex items-start gap-2 rounded-2xl border border-amber-300/25 bg-amber-400/10 px-3 py-2 text-[11.5px] leading-relaxed text-amber-100"
					>
						<TriangleExclamationPoint class="mt-0.5 h-4 w-4 shrink-0 text-amber-200" />
						<span class="min-w-0 flex-1 [overflow-wrap:anywhere]">{options.failure_reason}</span>
					</div>
				{/if}
				{#if error}
					<div
						class="mb-3 flex items-start gap-2 rounded-2xl border border-rose-400/25 bg-rose-500/[0.1] px-3 py-2 text-[11.5px] leading-relaxed text-rose-100"
					>
						<TriangleExclamationPoint class="mt-0.5 h-4 w-4 shrink-0 text-rose-200" />
						<span class="min-w-0 flex-1 [overflow-wrap:anywhere]">{error}</span>
						<button
							type="button"
							class="shrink-0 font-semibold text-rose-100 underline decoration-rose-300/40 underline-offset-2 hover:text-white"
							onclick={onretry}
						>
							Retry
						</button>
					</div>
				{/if}

				{#if onselectmixmode && autoDjEnabled}
					<div
						class="mb-3 flex items-center justify-between gap-3 rounded-2xl border border-white/[0.08] bg-white/[0.03] px-3 py-2.5"
					>
						<div class="min-w-0">
							<span class="block text-[12px] font-semibold text-white/90">Smart mix mode</span>
							<span class="mt-0.5 block text-[10.5px] leading-relaxed text-white/45">
								Balanced keeps effects conservative; Bold prefers bigger effects when safe.
							</span>
						</div>
						<div
							class="inline-flex shrink-0 rounded-full border border-white/10 bg-black/30 p-0.5"
							role="group"
							aria-label="Smart mix mode"
						>
							{#each MIX_MODES as mode (mode)}
								<button
									type="button"
									class="rounded-full px-2.5 py-1 text-[11px] font-semibold transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-50 {mixMode ===
									mode
										? 'bg-fuchsia-500/25 text-white'
										: 'text-white/55 hover:text-white'}"
									aria-pressed={mixMode === mode}
									disabled={busy || mixModeBusy}
									onclick={() => onselectmixmode(mode)}
								>
									{mode === 'balanced' ? 'Balanced' : 'Bold'}
								</button>
							{/each}
						</div>
					</div>
				{/if}

				<div class="space-y-2">
					<button
						type="button"
						class="flex w-full items-start gap-2.5 rounded-2xl border px-3 py-2.5 text-left transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:pointer-events-none disabled:opacity-50 {autoSelected
							? 'border-fuchsia-300/35 bg-fuchsia-500/[0.12]'
							: 'border-white/[0.08] bg-white/[0.03] hover:border-white/15 hover:bg-white/[0.06]'}"
						aria-pressed={autoSelected}
						disabled={busy}
						onclick={() => onselect(null)}
					>
						<span
							class="mt-0.5 flex h-5 w-5 shrink-0 items-center justify-center rounded-full border {autoSelected
								? 'border-fuchsia-300/60 bg-fuchsia-500/30 text-white'
								: 'border-white/20 text-transparent'}"
						>
							{#if saving === '__auto__'}
								<LoaderCircle class="h-3 w-3 animate-spin text-white" />
							{:else}
								<Check class="h-3 w-3" />
							{/if}
						</span>
						<span class="min-w-0 flex-1">
							<span class="block text-[13px] font-semibold text-white/95">
								Auto (recommended)
							</span>
							<span class="mt-0.5 block text-[11px] leading-relaxed text-white/45">
								{#if options.failure_reason}
									Auto-DJ couldn't attach this mix ({options.current_style
										? styleLabel(options.current_style)
										: 'planned transition'}); a standard fade will be used unless you pick another
									style.
								{:else if options.current_style}
									Auto-DJ will pick the best compatible mix — currently
									{styleLabel(options.current_style)}.
								{:else}
									Let Auto-DJ choose a mix from analysis, BPM, key and vocal cues.
								{/if}
							</span>
						</span>
					</button>

					{#each options.options as option (option.style)}
						{const selected = $derived(option.selected)}
						{const optionBusy = $derived(saving === option.style)}
						<button
							type="button"
							class="flex w-full items-start gap-2.5 rounded-2xl border px-3 py-2.5 text-left transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:pointer-events-none disabled:opacity-45 {selected
								? 'border-fuchsia-300/35 bg-fuchsia-500/[0.12]'
								: 'border-white/[0.08] bg-white/[0.03] hover:border-white/15 hover:bg-white/[0.06]'}"
							aria-pressed={selected}
							disabled={!option.available || busy}
							title={option.reason ?? optionLabel(option)}
							onclick={() => onselect(option.style)}
						>
							<span
								class="mt-0.5 flex h-5 w-5 shrink-0 items-center justify-center rounded-full border {selected
									? 'border-fuchsia-300/60 bg-fuchsia-500/30 text-white'
									: 'border-white/20 text-transparent'}"
							>
								{#if optionBusy}
									<LoaderCircle class="h-3 w-3 animate-spin text-white" />
								{:else}
									<Check class="h-3 w-3" />
								{/if}
							</span>
							<span class="min-w-0 flex-1">
								<span class="flex flex-wrap items-center gap-x-2 gap-y-0.5">
									<span class="text-[13px] font-semibold text-white/95">
										{optionLabel(option)}
									</span>
									{#if !option.available}
										<span
											class="inline-flex items-center rounded-full border border-white/[0.08] bg-white/[0.04] px-1.5 py-0.5 text-[9px] font-bold tracking-wide text-white/45 uppercase"
										>
											Unavailable
										</span>
									{/if}
								</span>
								{#if option.reason}
									<span
										class="mt-0.5 block text-[11px] leading-relaxed [overflow-wrap:anywhere] {option.available
											? 'text-white/45'
											: 'text-rose-100/65'}"
									>
										{option.reason}
									</span>
								{:else if !option.available}
									<span class="mt-0.5 block text-[11px] leading-relaxed text-rose-100/65">
										Not compatible with these tracks.
									</span>
								{/if}
							</span>
						</button>
					{/each}
				</div>

				<p class="mt-3 text-[11px] leading-relaxed text-white/40">
					Applies to the upcoming transition on this track. If Auto-DJ has already started mixing,
					the current transition keeps going.
				</p>
			{/if}
		</div>
	</div>
</div>
