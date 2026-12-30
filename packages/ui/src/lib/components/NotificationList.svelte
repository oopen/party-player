<script lang="ts">
	import {
		filterNotifications,
		groupNotifications,
		type NotificationCategoryFilter,
		type NotificationLike
	} from '@party-player/shared';
	import { useI18n } from '../i18n/svelte.svelte';
	import { cn } from '../utils';

	type Props = {
		notifications: NotificationLike[];
		category?: NotificationCategoryFilter;
		unreadOnly?: boolean;
		includeMuted?: boolean;
		emptyLabel?: string;
		class?: string;
		onMarkRead?: (item: NotificationLike) => void;
		onDismiss?: (item: NotificationLike) => void;
	};

	let {
		notifications,
		category = 'all',
		unreadOnly = false,
		includeMuted = false,
		emptyLabel,
		class: className = '',
		onMarkRead,
		onDismiss
	}: Props = $props();

	const i18n = useI18n();
	const groups = $derived(
		groupNotifications(filterNotifications(notifications, { category, unreadOnly, includeMuted }))
	);

	function timeLabel(timestampSecs: number | null | undefined): string {
		if (
			typeof timestampSecs !== 'number' ||
			!Number.isFinite(timestampSecs) ||
			timestampSecs <= 0
		) {
			return '';
		}
		return i18n.formatRelativeTime(new Date(timestampSecs * 1000));
	}
</script>

<div class={cn('min-w-0', className)}>
	{#if groups.length === 0}
		<p class="px-1 py-6 text-center text-sm text-white/45">
			{emptyLabel ?? i18n.t('notifications.empty')}
		</p>
	{:else}
		<div class="flex flex-col gap-4">
			{#each groups as group (group.category)}
				<section aria-label={i18n.t(group.labelKey)}>
					<div class="mb-1.5 flex items-center justify-between px-1">
						<h3 class="text-[11px] font-semibold tracking-[0.14em] text-white/45 uppercase">
							{i18n.t(group.labelKey)}
						</h3>
						{#if group.unreadCount > 0}
							<span
								class="rounded-full bg-fuchsia-500/20 px-2 py-0.5 text-[10px] font-semibold text-fuchsia-100"
							>
								{group.unreadCount}
							</span>
						{/if}
					</div>
					<ul class="flex flex-col gap-1.5">
						{#each group.items as item (item.id)}
							{@const time = timeLabel(item.timestamp_secs)}
							<li
								class={cn(
									'flex items-start gap-3 rounded-2xl border px-3 py-2.5',
									item.read
										? 'border-white/[0.06] bg-white/[0.02]'
										: 'border-fuchsia-400/20 bg-fuchsia-500/[0.06]'
								)}
							>
								<span
									class={cn(
										'mt-1.5 h-2 w-2 shrink-0 rounded-full',
										item.read ? 'bg-white/20' : 'bg-fuchsia-300'
									)}
									aria-hidden="true"
								></span>
								<div class="min-w-0 flex-1">
									<p class="text-sm font-semibold text-white">{item.title}</p>
									{#if item.detail}
										<p class="mt-0.5 text-xs text-white/60">{item.detail}</p>
									{/if}
									{#if time}
										<p class="mt-1 text-[11px] text-white/35">{time}</p>
									{/if}
								</div>
								{#if !item.read && onMarkRead}
									<button
										type="button"
										class="shrink-0 rounded-full border border-white/10 px-2 py-1 text-[11px] text-white/70 hover:bg-white/[0.07] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
										aria-label={i18n.t('notifications.markRead')}
										onclick={() => onMarkRead(item)}
									>
										{i18n.t('notifications.markRead')}
									</button>
								{/if}
								{#if onDismiss}
									<button
										type="button"
										class="shrink-0 rounded-full border border-white/10 px-2 py-1 text-[11px] text-white/60 hover:bg-white/[0.07] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
										aria-label={i18n.t('notifications.dismiss')}
										onclick={() => onDismiss(item)}
									>
										{i18n.t('notifications.dismiss')}
									</button>
								{/if}
							</li>
						{/each}
					</ul>
				</section>
			{/each}
		</div>
	{/if}
</div>
