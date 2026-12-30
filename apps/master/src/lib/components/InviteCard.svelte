<script lang="ts">
	import { Copy, Globe, LoaderCircle, QrCode, Wifi } from '@lucide/svelte';
	import { buttonClass } from '../ui';

	interface Props {
		active: boolean;
		opening: boolean;
		qrSvg: string;
		usingPublic: boolean;
		publicAvailable: boolean;
		embedded?: boolean;
		onshare: () => void;
		ontoggle: () => void;
	}

	let {
		active,
		opening,
		qrSvg,
		usingPublic,
		publicAvailable,
		embedded = false,
		onshare,
		ontoggle
	}: Props = $props();
</script>

<section
	aria-label="Invite"
	class={embedded
		? 'rounded-2xl border border-white/[0.07] bg-white/[0.03] p-3'
		: 'sticky bottom-0 z-10 mt-auto shrink-0 border-t border-white/[0.07] bg-[#0a0812] p-3'}
>
	<div class="flex items-center justify-between gap-2">
		<p class="text-[10px] font-bold tracking-[0.18em] text-white/45 uppercase">Invite</p>
		{#if active}
			<span class="inline-flex items-center gap-1 text-[10px] font-semibold text-emerald-200">
				<span class="live-dot h-1.5 w-1.5 rounded-full bg-emerald-400"></span>
				Open
			</span>
		{:else if opening}
			<span class="inline-flex items-center gap-1 text-[10px] font-semibold text-amber-200">
				<LoaderCircle class="h-3 w-3 animate-spin" />
				Opening
			</span>
		{:else}
			<span class="text-[10px] font-semibold text-white/35">Offline</span>
		{/if}
	</div>

	{#if active}
		<div class="mt-2.5 flex justify-center">
			<div
				class="qr-frame w-full overflow-hidden bg-white p-2 shadow-[0_14px_30px_-16px_rgba(0,0,0,0.85)] ring-1 ring-white/20 {embedded
					? 'max-w-[min(68vw,280px)] rounded-2xl'
					: 'rounded-xl'}"
			>
				{#if qrSvg}
					{@html qrSvg}
				{:else}
					<div
						class="flex aspect-square items-center justify-center text-center text-[10px] font-semibold text-slate-500"
					>
						QR unavailable
					</div>
				{/if}
			</div>
		</div>
		<button
			type="button"
			class={buttonClass('primary', 'sm', 'mt-2.5 w-full px-2 text-[11px]')}
			onclick={onshare}
			title="Share or copy the invite link"
		>
			<Copy class="h-3.5 w-3.5" />
			Share / Copy link
		</button>
		{#if publicAvailable}
			<div
				class="mt-2 grid grid-cols-2 gap-1 rounded-xl border border-white/[0.06] bg-black/20 p-1"
				role="group"
				aria-label="Invite route"
			>
				<button
					type="button"
					class="inline-flex h-7 items-center justify-center gap-1 rounded-lg text-[10px] font-semibold transition {!usingPublic
						? 'bg-accent-gradient text-white shadow-[0_6px_16px_-8px_rgba(217,70,239,0.8)]'
						: 'text-white/50 hover:bg-white/[0.06] hover:text-white'}"
					aria-pressed={!usingPublic}
					onclick={() => {
						if (usingPublic) ontoggle();
					}}
				>
					<Wifi class="h-3 w-3" />
					LAN
				</button>
				<button
					type="button"
					class="inline-flex h-7 items-center justify-center gap-1 rounded-lg text-[10px] font-semibold transition {usingPublic
						? 'bg-accent-gradient text-white shadow-[0_6px_16px_-8px_rgba(217,70,239,0.8)]'
						: 'text-white/50 hover:bg-white/[0.06] hover:text-white'}"
					aria-pressed={usingPublic}
					onclick={() => {
						if (!usingPublic) ontoggle();
					}}
				>
					<Globe class="h-3 w-3" />
					Tunnel
				</button>
			</div>
		{/if}
	{:else if opening}
		<div class="mt-2.5 space-y-2" aria-busy="true">
			<div class="flex justify-center">
				<div
					class="skeleton aspect-square w-full {embedded
						? 'max-w-[min(68vw,280px)] rounded-2xl'
						: 'rounded-xl'}"
				></div>
			</div>
			<div class="skeleton h-9 rounded-full"></div>
		</div>
	{:else}
		<div
			class="mt-2.5 flex flex-col items-center gap-1.5 rounded-xl border border-dashed border-white/10 px-2 py-4 text-center"
		>
			<QrCode class="h-6 w-6 text-white/30" />
			<p class="text-[11px] leading-relaxed text-white/45">
				The invite QR appears here when the party starts.
			</p>
		</div>
	{/if}
</section>
