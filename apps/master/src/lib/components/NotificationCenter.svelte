<script lang="ts">
	import { onMount, tick } from 'svelte';
	import {
		Bell,
		BellOff,
		CheckCheck,
		Heart,
		Inbox,
		ListMusic,
		LoaderCircle,
		SkipForward,
		Trash2,
		Users,
		X
	} from '@lucide/svelte';
	import { filterNotifications, sortNotifications } from '@party-player/shared';
	import type {
		NotificationCategory,
		NotificationEntry,
		NotificationState,
		NotificationTone
	} from '../api';
	import { buttonClass } from '../ui';

	type NotificationFilter = 'all' | NotificationCategory;

	interface Props {
		notificationState: NotificationState;
		actionBusy: string | null;
		onclose: () => void;
		onmarkread: (id: string) => void;
		onmarkallread: () => void;
		onclear: () => void;
	}

	let { notificationState, actionBusy, onclose, onmarkread, onmarkallread, onclear }: Props =
		$props();

	const FILTERS: { value: NotificationFilter; label: string }[] = [
		{ value: 'all', label: 'All' },
		{ value: 'guest_presence', label: 'Guests' },
		{ value: 'skip_votes', label: 'Skip votes' },
		{ value: 'likes', label: 'Likes' },
		{ value: 'queue', label: 'Queue' }
	];

	const CATEGORY_LABELS: Record<NotificationCategory, string> = {
		guest_presence: 'Guests',
		skip_votes: 'Skip votes',
		likes: 'Likes',
		queue: 'Queue'
	};

	const TONE_CLASSES: Record<NotificationTone, string> = {
		info: 'border-violet-400/20 bg-violet-500/10 text-violet-100',
		success: 'border-emerald-400/20 bg-emerald-500/10 text-emerald-100',
		warning: 'border-amber-400/25 bg-amber-500/10 text-amber-100'
	};

	let filter = $state<NotificationFilter>('all');
	let dialogEl = $state<HTMLDivElement | null>(null);
	let closeBtnEl = $state<HTMLButtonElement | null>(null);
	let nowSecs = $state(Math.floor(Date.now() / 1000));

	const items = $derived(Array.isArray(notificationState.items) ? notificationState.items : []);
	const unreadCount = $derived(
		typeof notificationState.unread_count === 'number'
			? notificationState.unread_count
			: items.filter((item) => !item.read).length
	);
	const sortedItems = $derived(sortNotifications(items));
	const visibleItems = $derived(
		filterNotifications(sortedItems, { category: filter, includeMuted: true })
	);
	const filterLabel = $derived(
		filter === 'all' ? 'all' : (CATEGORY_LABELS[filter] ?? 'selected').toLowerCase()
	);

	onMount(() => {
		void tick().then(() => closeBtnEl?.focus());
		const timer = setInterval(() => {
			nowSecs = Math.floor(Date.now() / 1000);
		}, 30_000);
		return () => clearInterval(timer);
	});

	function trapFocus(event: KeyboardEvent) {
		const container = dialogEl;
		if (!container) return;
		const focusables = Array.from(
			container.querySelectorAll<HTMLElement>(
				'button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), a[href], summary, [tabindex]:not([tabindex="-1"])'
			)
		).filter(
			(element) =>
				!element.hasAttribute('hidden') &&
				element.getClientRects().length > 0 &&
				!element.closest('[hidden]')
		);
		if (focusables.length === 0) {
			event.preventDefault();
			container.focus();
			return;
		}
		const first = focusables[0];
		const last = focusables[focusables.length - 1];
		const active = document.activeElement;
		if (event.shiftKey) {
			if (active === first || !container.contains(active)) {
				event.preventDefault();
				last.focus();
			}
		} else if (active === last) {
			event.preventDefault();
			first.focus();
		}
	}

	function handleWindowKeydown(event: KeyboardEvent) {
		if (event.key === 'Escape') {
			event.preventDefault();
			onclose();
			return;
		}
		if (event.key === 'Tab') trapFocus(event);
	}

	function markRead(item: NotificationEntry) {
		if (item.read || actionBusy !== null) return;
		onmarkread(item.id);
	}

	function timestampIso(seconds: number): string | undefined {
		if (!Number.isFinite(seconds) || seconds <= 0) return undefined;
		try {
			return new Date(seconds * 1000).toISOString();
		} catch {
			return undefined;
		}
	}

	function fullTimestamp(seconds: number): string {
		if (!Number.isFinite(seconds) || seconds <= 0) return 'Unknown time';
		try {
			return new Intl.DateTimeFormat(undefined, {
				dateStyle: 'medium',
				timeStyle: 'short'
			}).format(new Date(seconds * 1000));
		} catch {
			return new Date(seconds * 1000).toLocaleString();
		}
	}

	function relativeTimestamp(seconds: number): string {
		if (!Number.isFinite(seconds) || seconds <= 0) return 'Unknown time';
		const delta = Math.max(0, nowSecs - seconds);
		if (delta < 10) return 'Just now';
		if (delta < 60) return `${delta}s ago`;
		const mins = Math.floor(delta / 60);
		if (mins < 60) return `${mins}m ago`;
		const hours = Math.floor(mins / 60);
		if (hours < 24) return `${hours}h ago`;
		const days = Math.floor(hours / 24);
		if (days < 7) return `${days}d ago`;
		return fullTimestamp(seconds);
	}
</script>

<svelte:window onkeydown={handleWindowKeydown} />

<div
	class="fixed inset-0 z-[75] flex items-start justify-center p-2 pt-[calc(env(safe-area-inset-top)+0.5rem)] sm:justify-end sm:p-4 sm:pt-20 sm:pr-4"
>
	<button
		type="button"
		class="absolute inset-0 cursor-default bg-black/70"
		onclick={onclose}
		aria-label="Close notifications"
	></button>
	<div
		bind:this={dialogEl}
		id="notification-center"
		role="dialog"
		aria-modal="true"
		aria-labelledby="notification-center-title"
		tabindex="-1"
		class="relative flex max-h-[min(86dvh,720px)] w-full max-w-[430px] flex-col overflow-hidden rounded-[26px] border border-white/10 bg-[#14101f] shadow-[0_40px_90px_-30px_rgba(0,0,0,0.95)] outline-none"
	>
		<div
			class="flex shrink-0 items-start justify-between gap-3 border-b border-white/[0.07] px-4 py-3.5"
		>
			<div class="flex min-w-0 items-center gap-2.5">
				<span
					class="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border border-fuchsia-400/20 bg-fuchsia-500/10 text-fuchsia-100"
				>
					<Bell class="h-4 w-4" />
				</span>
				<div class="min-w-0">
					<div class="flex flex-wrap items-center gap-2">
						<h2
							id="notification-center-title"
							class="text-sm font-extrabold tracking-tight text-white sm:text-base"
						>
							Notifications
						</h2>
						<span
							class="inline-flex h-5 min-w-5 items-center justify-center rounded-full border px-1.5 text-[10px] font-bold tabular-nums {unreadCount >
							0
								? 'border-fuchsia-300/25 bg-fuchsia-500/20 text-fuchsia-100'
								: 'border-white/[0.08] bg-white/[0.04] text-white/45'}"
							aria-label="{unreadCount} unread notification{unreadCount === 1 ? '' : 's'}"
							title="{unreadCount} unread"
						>
							{unreadCount > 99 ? '99+' : unreadCount}
						</span>
						<span class="text-[11px] font-semibold text-white/40">
							{unreadCount === 0 ? 'All caught up' : 'unread'}
						</span>
					</div>
					<p class="mt-0.5 text-[11px] leading-snug text-white/45">
						Party events from live guest and playback activity.
					</p>
				</div>
			</div>
			<button
				bind:this={closeBtnEl}
				type="button"
				class="flex h-9 w-9 shrink-0 items-center justify-center rounded-full border border-white/10 bg-white/[0.05] text-white/70 transition hover:bg-white/[0.1] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
				onclick={onclose}
				aria-label="Close notifications"
				title="Close"
			>
				<X class="h-4 w-4" />
			</button>
		</div>

		<div
			class="flex shrink-0 flex-wrap items-center gap-1.5 border-b border-white/[0.07] bg-black/15 px-4 py-2.5"
			role="group"
			aria-label="Filter notifications by category"
		>
			{#each FILTERS as option (option.value)}
				<button
					type="button"
					class="inline-flex h-7 items-center justify-center rounded-full border px-2.5 text-[11px] font-semibold transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none {filter ===
					option.value
						? 'border-fuchsia-300/25 bg-fuchsia-500/15 text-fuchsia-50'
						: 'border-white/[0.08] bg-white/[0.03] text-white/55 hover:border-white/15 hover:bg-white/[0.06] hover:text-white'}"
					aria-pressed={filter === option.value}
					onclick={() => (filter = option.value)}
				>
					{option.label}
				</button>
			{/each}
		</div>

		<div class="min-h-0 flex-1 overflow-y-auto overscroll-contain">
			{#if visibleItems.length === 0}
				<div class="flex flex-col items-center justify-center px-6 py-10 text-center">
					<span
						class="flex h-12 w-12 items-center justify-center rounded-2xl border border-white/[0.07] bg-white/[0.04] text-white/35"
					>
						<Inbox class="h-5 w-5" />
					</span>
					<p class="mt-3 text-sm font-semibold text-white/80">
						{filter === 'all' ? 'No notifications yet' : `No ${filterLabel} notifications`}
					</p>
					<p class="mt-1 max-w-[260px] text-xs leading-relaxed text-white/45">
						{filter === 'all'
							? 'Guest joins, skip votes, likes and queue events will appear here. Muted categories stay in history without toasts.'
							: 'Try another category or show all notifications.'}
					</p>
					{#if filter !== 'all'}
						<button
							type="button"
							class={buttonClass('secondary', 'sm', 'mt-3')}
							onclick={() => (filter = 'all')}
						>
							Show all
						</button>
					{/if}
				</div>
			{:else}
				<ul class="divide-y divide-white/[0.05]" aria-label="Notification history">
					{#each visibleItems as item (item.id)}
						<li>
							<button
								type="button"
								class="flex w-full items-start gap-3 px-4 py-3 text-left transition focus-visible:bg-white/[0.05] focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none focus-visible:ring-inset {item.read
									? 'bg-transparent hover:bg-white/[0.025]'
									: 'bg-fuchsia-500/[0.04] hover:bg-fuchsia-500/[0.08]'} {actionBusy !== null ||
								item.read
									? 'cursor-default'
									: 'cursor-pointer'}"
								onclick={() => markRead(item)}
								title={item.read ? item.title : `Mark “${item.title}” as read`}
								aria-label={item.read
									? `${item.title}. ${CATEGORY_LABELS[item.category] ?? 'Party'}, read.`
									: `${item.title}. ${CATEGORY_LABELS[item.category] ?? 'Party'}, unread. Mark as read.`}
							>
								<span
									class="mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center rounded-xl border {TONE_CLASSES[
										item.tone
									] ?? TONE_CLASSES.info}"
								>
									{#if item.category === 'guest_presence'}
										<Users class="h-4 w-4" />
									{:else if item.category === 'skip_votes'}
										<SkipForward class="h-4 w-4" />
									{:else if item.category === 'likes'}
										<Heart class="h-4 w-4" />
									{:else if item.category === 'queue'}
										<ListMusic class="h-4 w-4" />
									{:else}
										<Bell class="h-4 w-4" />
									{/if}
								</span>
								<span class="min-w-0 flex-1">
									<span class="flex items-start justify-between gap-2">
										<span
											class="min-w-0 text-[13px] leading-snug font-semibold [overflow-wrap:anywhere] {item.read
												? 'text-white/65'
												: 'text-white'}"
										>
											{item.title}
										</span>
										<span class="mt-0.5 flex shrink-0 items-center gap-1.5">
											{#if item.count > 1}
												<span
													class="inline-flex h-5 min-w-5 items-center justify-center rounded-full border border-white/10 bg-white/[0.06] px-1.5 text-[10px] font-bold text-white/70 tabular-nums"
													title="{item.count} grouped events"
													aria-label="{item.count} grouped events"
												>
													×{item.count > 99 ? '99+' : item.count}
												</span>
											{/if}
											{#if !item.read}
												<span
													class="h-2 w-2 rounded-full bg-fuchsia-400 shadow-[0_0_8px_rgba(217,70,239,0.8)]"
													aria-hidden="true"
												></span>
											{/if}
										</span>
									</span>
									{#if item.detail}
										<span
											class="mt-1 block text-[11.5px] leading-relaxed [overflow-wrap:anywhere] {item.read
												? 'text-white/45'
												: 'text-white/60'}"
										>
											{item.detail}
										</span>
									{/if}
									<span
										class="mt-1.5 flex flex-wrap items-center gap-x-2 gap-y-1 text-[10px] font-semibold text-white/40"
									>
										<span class="tracking-[0.12em] text-white/35 uppercase">
											{CATEGORY_LABELS[item.category] ?? 'Party'}
										</span>
										<span aria-hidden="true">·</span>
										<time
											datetime={timestampIso(item.timestamp_secs)}
											title={fullTimestamp(item.timestamp_secs)}
										>
											{relativeTimestamp(item.timestamp_secs)}
										</time>
										{#if item.muted}
											<span
												class="inline-flex items-center gap-1 rounded-full border border-amber-300/20 bg-amber-400/10 px-1.5 py-0.5 text-[9.5px] tracking-[0.08em] text-amber-200/80 uppercase"
												title="Muted — kept in history without a toast"
											>
												<BellOff class="h-2.5 w-2.5" />
												Muted
											</span>
										{/if}
									</span>
								</span>
							</button>
						</li>
					{/each}
				</ul>
			{/if}
		</div>

		<div
			class="flex shrink-0 items-center justify-between gap-2 border-t border-white/[0.07] bg-black/20 px-4 py-3"
		>
			<button
				type="button"
				class={buttonClass('secondary', 'sm')}
				onclick={onmarkallread}
				disabled={unreadCount === 0 || actionBusy !== null}
				title="Mark every notification as read"
			>
				{#if actionBusy === 'all'}
					<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
				{:else}
					<CheckCheck class="h-3.5 w-3.5" />
				{/if}
				Mark all read
			</button>
			<button
				type="button"
				class={buttonClass('dangerGhost', 'sm')}
				onclick={onclear}
				disabled={items.length === 0 || actionBusy !== null}
				title="Clear notification history"
			>
				{#if actionBusy === 'clear'}
					<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
				{:else}
					<Trash2 class="h-3.5 w-3.5" />
				{/if}
				Clear
			</button>
		</div>
	</div>
</div>
