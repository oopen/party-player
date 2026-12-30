<script lang="ts">
	import { formatLastSeen } from '@party-player/shared';
	import { useI18n } from '../i18n/svelte.svelte';
	import { cn } from '../utils';
	import type { MemberListEntry } from '../types';
	import Avatar from './Avatar.svelte';
	import Badge from './Badge.svelte';

	type Props = {
		entries: MemberListEntry[];
		myParticipantId?: string | null;
		hostLabel?: string;
		emptyLabel?: string;
		class?: string;
	};

	let {
		entries,
		myParticipantId = null,
		hostLabel,
		emptyLabel,
		class: className = ''
	}: Props = $props();

	const i18n = useI18n();
	const sorted = $derived.by(() => {
		const hostId = entries.find((entry) => entry.is_host)?.participant;
		return [...entries]
			.filter((entry) => entry && typeof entry.participant === 'string')
			.sort((left, right) => {
				const leftHost = left.participant === 'host' || left.is_host || left.participant === hostId;
				const rightHost =
					right.participant === 'host' || right.is_host || right.participant === hostId;
				if (leftHost !== rightHost) return leftHost ? -1 : 1;
				if (Boolean(left.online) !== Boolean(right.online)) return left.online ? -1 : 1;
				return (left.display_name || '')
					.toLowerCase()
					.localeCompare((right.display_name || '').toLowerCase());
			});
	});

	function statusFor(entry: MemberListEntry): string {
		if (entry.online || entry.is_host || entry.participant === 'host') {
			return i18n.t('a11y.onlineStatus');
		}
		return formatLastSeen(entry.last_seen_secs, {
			offline: i18n.t('common.offline'),
			justNow: i18n.t('common.seenJustNow'),
			seconds: (count) => i18n.t('common.seenSeconds', { count }),
			minutes: (count) => i18n.t('common.seenMinutes', { count }),
			hours: (count) => i18n.t('common.seenHours', { count })
		});
	}
</script>

<div class={cn('min-w-0', className)}>
	{#if sorted.length === 0}
		<p class="px-1 py-4 text-center text-sm text-white/45">
			{emptyLabel ?? i18n.t('guest.room.membersEmpty')}
		</p>
	{:else}
		<ul class="flex flex-col gap-1.5">
			{#each sorted as entry (entry.participant)}
				{@const isMe = Boolean(myParticipantId && entry.participant === myParticipantId)}
				{@const online = Boolean(entry.online) || entry.is_host || entry.participant === 'host'}
				{@const isHost = Boolean(entry.is_host) || entry.participant === 'host'}
				{@const status = statusFor(entry)}
				<li
					class={cn(
						'flex items-center gap-3 rounded-2xl border px-2.5 py-2',
						isMe
							? 'border-fuchsia-400/25 bg-fuchsia-500/[0.07]'
							: 'border-white/[0.06] bg-white/[0.025]'
					)}
				>
					<Avatar name={entry.display_name} size="md" {online} showStatus statusLabel={status} />
					<div class="min-w-0 flex-1">
						<div class="flex flex-wrap items-center gap-1.5">
							<span class="truncate text-sm font-semibold text-white">
								{entry.display_name?.trim() || i18n.t('common.guest')}
							</span>
							{#if isMe}
								<Badge tone="violet">{i18n.t('common.you')}</Badge>
							{/if}
							{#if isHost}
								<Badge tone="amber">{hostLabel?.trim() || i18n.t('common.host')}</Badge>
							{/if}
						</div>
						<p class="mt-0.5 text-xs text-white/50">{status}</p>
					</div>
				</li>
			{/each}
		</ul>
	{/if}
</div>
