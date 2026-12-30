<script lang="ts">
	import { onMount } from 'svelte';
	import { ExternalLink, LogOut, Users } from '@lucide/svelte';
	import { Button, MemberList, Surface, useI18n, type MemberListEntry } from '@party-player/ui';
	import type { GuestController } from '../lib/guest-state.svelte';

	let {
		controller,
		onLeave
	}: {
		controller: GuestController;
		onLeave: () => void;
	} = $props();
	const i18n = useI18n();

	onMount(() => {
		void controller.fetchPresenceIfNeeded();
	});

	const memberById = $derived.by(() => {
		const map = new Map<string, { is_host: boolean }>();
		for (const member of controller.snapshot?.members ?? []) {
			map.set(member.participant, { is_host: Boolean(member.is_host) });
		}
		return map;
	});
	const entries = $derived<MemberListEntry[]>(
		controller.presence.map((entry) => ({
			participant: entry.participant,
			display_name: entry.display_name,
			online: entry.online || entry.participant === 'host',
			last_seen_secs: entry.last_seen_secs,
			is_host: entry.participant === 'host' || Boolean(memberById.get(entry.participant)?.is_host)
		}))
	);
	const onlineCount = $derived(entries.filter((entry) => entry.online).length);
	const connectionText = $derived(
		i18n.t('guest.room.connectionInfo', {
			party: controller.partyName,
			status: i18n.t(controller.connectionLabelKey())
		})
	);
</script>

<div class="flex flex-col gap-3">
	<Surface tone="panel" class="p-4">
		<div class="flex items-center justify-between gap-2">
			<div class="flex items-center gap-2">
				<Users class="h-4 w-4 text-white/50" aria-hidden="true" />
				<h2 class="text-sm font-semibold text-white">{i18n.t('guest.room.title')}</h2>
			</div>
			<span
				class="rounded-full border border-white/10 bg-white/[0.05] px-2.5 py-1 text-[11px] font-semibold text-white/65"
			>
				{i18n.t('queue.onlineCount', { count: onlineCount })}
			</span>
		</div>
		<div class="mt-3">
			<MemberList
				{entries}
				myParticipantId={controller.myParticipantId}
				hostLabel={controller.hostLabel}
			/>
		</div>
	</Surface>

	<Surface tone="panel" class="p-4">
		<h2 class="text-sm font-semibold text-white">{i18n.t('guest.room.tvLink')}</h2>
		<p class="mt-1 text-xs text-white/50">{i18n.t('guest.room.tvLinkHint')}</p>
		<a
			class="mt-3 inline-flex min-h-11 items-center justify-center gap-2 rounded-full border border-sky-400/25 bg-sky-500/10 px-4 text-sm font-semibold text-sky-100 transition hover:bg-sky-500/20 focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none motion-reduce:transition-none"
			href={controller.screenHref}
			target="_blank"
			rel="noopener"
		>
			<ExternalLink class="h-4 w-4" aria-hidden="true" />
			{i18n.t('guest.room.tvLink')}
		</a>
	</Surface>

	<Surface tone="panel" class="p-4">
		<h2 class="text-sm font-semibold text-white">{i18n.t('guest.room.connectionTitle')}</h2>
		<p class="mt-1 text-sm text-white/60">{connectionText}</p>
		<p class="mt-1 text-xs text-white/40">{controller.myParticipantId ?? ''}</p>
	</Surface>

	<Surface tone="panel" class="p-4">
		<h2 class="text-sm font-semibold text-white">{i18n.t('guest.room.leaveTitle')}</h2>
		<p class="mt-1 text-xs text-white/50">{i18n.t('guest.room.leaveHint')}</p>
		<Button variant="danger" size="md" class="mt-3" onclick={onLeave}>
			<LogOut class="h-4 w-4" aria-hidden="true" />
			{i18n.t('guest.room.leaveButton')}
		</Button>
	</Surface>
</div>
