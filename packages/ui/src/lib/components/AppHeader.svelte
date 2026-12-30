<script lang="ts">
	import type { Snippet } from 'svelte';
	import { Disc3 } from '@lucide/svelte';
	import { useI18n } from '../i18n/svelte.svelte';
	import { cn } from '../utils';
	import Spinner from './Spinner.svelte';

	type ConnectionState = 'live' | 'connecting' | 'reconnecting' | 'offline' | 'ended';

	type Props = {
		partyName?: string;
		brandLabel?: string;
		connection?: ConnectionState;
		class?: string;
		actions?: Snippet;
	};

	let {
		partyName,
		brandLabel,
		connection = 'connecting',
		class: className = '',
		actions
	}: Props = $props();

	const i18n = useI18n();
	const resolvedParty = $derived(partyName?.trim() || i18n.t('common.appName'));
	const connectionLabel = $derived(
		connection === 'live'
			? i18n.t('guest.header.connectionLive')
			: connection === 'reconnecting'
				? i18n.t('guest.header.connectionReconnecting')
				: connection === 'offline'
					? i18n.t('guest.header.connectionOffline')
					: connection === 'ended'
						? i18n.t('guest.header.connectionEnded')
						: i18n.t('guest.header.connectionConnecting')
	);
	const connectionClass = $derived(
		connection === 'live'
			? 'border-emerald-400/30 bg-emerald-500/15 text-emerald-100'
			: connection === 'offline' || connection === 'ended'
				? 'border-rose-400/25 bg-rose-500/10 text-rose-100'
				: 'border-amber-400/25 bg-amber-500/10 text-amber-100'
	);
	const showSpinner = $derived(connection === 'connecting' || connection === 'reconnecting');
</script>

<header
	class={cn(
		'pp-safe-top pp-safe-x sticky top-0 z-30 border-b border-white/[0.06] bg-ink-950/95',
		className
	)}
>
	<div class="mx-auto flex max-w-5xl items-center gap-3 pb-2">
		<span class="brand-mark" aria-hidden="true">
			<Disc3 class="h-5 w-5" />
		</span>
		<div class="min-w-0 flex-1">
			<p class="text-[10px] font-semibold tracking-[0.18em] text-white/40 uppercase">
				{brandLabel ?? i18n.t('guest.header.brand')}
			</p>
			<h1 class="truncate text-base font-bold tracking-tight text-white">{resolvedParty}</h1>
		</div>
		<span
			class={cn(
				'inline-flex min-h-8 shrink-0 items-center gap-1.5 rounded-full border px-2.5 py-1 text-[11px] font-semibold',
				connectionClass
			)}
			role="status"
			aria-live="polite"
		>
			{#if showSpinner}
				<Spinner size="sm" label="" />
			{:else}
				<span
					class={cn(
						'h-1.5 w-1.5 rounded-full',
						connection === 'live' ? 'bg-emerald-300' : 'bg-rose-300'
					)}
					aria-hidden="true"
				></span>
			{/if}
			{connectionLabel}
		</span>
		{#if actions}
			{@render actions()}
		{/if}
	</div>
</header>
