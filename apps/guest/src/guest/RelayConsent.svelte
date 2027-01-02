<script lang="ts">
	import { Button, Chip, Surface, useI18n } from '@party-player/ui';
	import {
		formatBytes,
		formatThroughput,
		type ConsentState,
		type RelayFamily
	} from '@party-player/shared';
	import type { GuestController } from '../lib/guest-state.svelte';
	import type { GuestRelayNotice } from '../lib/relay-state.svelte';

	let { controller }: { controller: GuestController } = $props();
	const i18n = useI18n();
	const relay = controller.relay;

	const families: readonly RelayFamily[] = ['ipv4', 'ipv6'];

	const consentKeys: Record<ConsentState, string> = {
		none: 'guest.relay.consentNone',
		prompted: 'guest.relay.consentPrompted',
		accepted: 'guest.relay.consentAccepted',
		declined: 'guest.relay.consentDeclined',
		revoked: 'guest.relay.consentRevoked'
	};

	const noticeKeys: Record<GuestRelayNotice, string> = {
		detection_failed: 'guest.relay.noticeDetectionFailed',
		probe_pending: 'guest.relay.noticeProbePending',
		probe_failed: 'guest.relay.noticeProbeFailed'
	};

	const lanes = $derived(families.map((family) => relay.lanes[family]));
	const promptFamilies = $derived(
		relay.promptFamilies.filter((family) => relay.lanes[family].consent === 'none')
	);
	const hasAccepted = $derived(lanes.some((lane) => lane.consent === 'accepted'));
	const hasRevoked = $derived(lanes.some((lane) => lane.consent === 'revoked'));

	let choiceIpv4 = $state(true);
	let choiceIpv6 = $state(true);

	const selectedFamilies = $derived<RelayFamily[]>([
		...(promptFamilies.includes('ipv4') && choiceIpv4 ? (['ipv4'] as RelayFamily[]) : []),
		...(promptFamilies.includes('ipv6') && choiceIpv6 ? (['ipv6'] as RelayFamily[]) : [])
	]);
	const noticeText = $derived(relay.notice ? i18n.t(noticeKeys[relay.notice]) : '');

	function familyLabel(family: RelayFamily): string {
		return i18n.t(family === 'ipv4' ? 'guest.relay.ipv4' : 'guest.relay.ipv6');
	}

	function laneStatusLabel(family: RelayFamily): string {
		const lane = relay.lanes[family];
		if (!lane.detected) {
			return i18n.t(relay.detecting ? 'guest.relay.laneChecking' : 'guest.relay.laneUnavailable');
		}
		if (lane.probeOk) {
			return i18n.t('guest.relay.laneThroughput', {
				speed: formatThroughput(lane.throughputKbps)
			});
		}
		return i18n.t('guest.relay.laneSpeedUnknown');
	}

	function acceptSelected(): void {
		if (selectedFamilies.length === 0) return;
		relay.accept(selectedFamilies);
	}
</script>

<Surface tone="panel" class="p-4" aria-label={i18n.t('guest.relay.title')}>
	<div class="flex items-start justify-between gap-2">
		<div class="min-w-0">
			<h2 class="text-sm font-semibold text-white">{i18n.t('guest.relay.title')}</h2>
			<p class="mt-1 text-xs leading-relaxed text-white/55">{i18n.t('guest.relay.privacy')}</p>
		</div>
		{#if relay.detecting}
			<span
				class="shrink-0 rounded-full border border-white/10 bg-white/[0.05] px-2.5 py-1 text-[11px] font-semibold text-white/65"
			>
				{i18n.t('guest.relay.detecting')}
			</span>
		{/if}
	</div>

	<div class="mt-3 grid gap-2">
		{#each lanes as lane (lane.family)}
			<div
				class="flex flex-wrap items-center justify-between gap-2 rounded-2xl border border-white/[0.07] bg-white/[0.03] px-3 py-2"
			>
				<div class="flex min-w-0 items-center gap-2">
					<span class="text-xs font-semibold text-white">{familyLabel(lane.family)}</span>
					<span class="text-xs text-white/55">{laneStatusLabel(lane.family)}</span>
				</div>
				<span
					class="rounded-full border border-white/10 bg-white/[0.05] px-2.5 py-1 text-[11px] font-semibold text-white/65"
				>
					{i18n.t(consentKeys[lane.consent])}
				</span>
			</div>
		{/each}
	</div>

	{#if promptFamilies.length > 0}
		<div class="mt-3 rounded-2xl border border-fuchsia-400/25 bg-fuchsia-500/10 p-3">
			<h3 class="text-sm font-semibold text-white">{i18n.t('guest.relay.promptTitle')}</h3>
			<p class="mt-1 text-xs leading-relaxed text-white/65">
				{i18n.t('guest.relay.promptBody')}
			</p>
			<div class="mt-3 flex flex-wrap items-center gap-2">
				{#if promptFamilies.includes('ipv4')}
					<Chip pressed={choiceIpv4} onclick={() => (choiceIpv4 = !choiceIpv4)}>
						{i18n.t('guest.relay.promptIpv4')}
					</Chip>
				{/if}
				{#if promptFamilies.includes('ipv6')}
					<Chip pressed={choiceIpv6} onclick={() => (choiceIpv6 = !choiceIpv6)}>
						{i18n.t('guest.relay.promptIpv6')}
					</Chip>
				{/if}
			</div>
			<div class="mt-2 flex flex-wrap items-center gap-2">
				<Button
					variant="primary"
					size="sm"
					disabled={selectedFamilies.length === 0}
					onclick={acceptSelected}
				>
					{i18n.t('guest.relay.share')}
				</Button>
				<Button variant="secondary" size="sm" onclick={() => relay.decline()}>
					{i18n.t('guest.relay.decline')}
				</Button>
			</div>
			<p class="mt-2 text-[11px] text-white/45">{i18n.t('guest.relay.promptNote')}</p>
		</div>
	{/if}

	{#if hasAccepted}
		<div class="mt-3 flex flex-wrap items-center gap-2">
			{#if relay.paused}
				<Button variant="secondary" size="sm" onclick={() => relay.resume()}>
					{i18n.t('guest.relay.resume')}
				</Button>
			{:else}
				<Button variant="secondary" size="sm" onclick={() => relay.pause()}>
					{i18n.t('guest.relay.pause')}
				</Button>
			{/if}
			<Button variant="dangerGhost" size="sm" onclick={() => relay.revoke()}>
				{i18n.t('guest.relay.revoke')}
			</Button>
		</div>
	{/if}

	{#if hasAccepted && !relay.paused}
		<p class="mt-2 text-xs text-emerald-100/80">{i18n.t('guest.relay.acceptedNotice')}</p>
	{:else if hasAccepted && relay.paused}
		<p class="mt-2 text-xs text-amber-100/80">{i18n.t('guest.relay.pausedNotice')}</p>
	{/if}
	{#if hasRevoked}
		<p class="mt-2 text-xs text-white/55">{i18n.t('guest.relay.revokedNotice')}</p>
	{/if}
	{#if noticeText}
		<p class="mt-2 text-xs text-white/55">{noticeText}</p>
	{/if}

	<div
		class="mt-3 flex flex-wrap items-center justify-between gap-2 border-t border-white/[0.06] pt-2.5"
	>
		<span class="text-[11px] font-semibold tracking-[0.12em] text-white/40 uppercase">
			{i18n.t('guest.relay.usageTitle')}
		</span>
		<span class="text-xs text-white/55">
			{i18n.t('guest.relay.usageJobs', { count: relay.usageJobs })} · {i18n.t(
				'guest.relay.usageBytes',
				{ bytes: formatBytes(relay.usageBytes) }
			)}
		</span>
	</div>
</Surface>
