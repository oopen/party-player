<script lang="ts">
	import { Download, LoaderCircle, X } from '@lucide/svelte';
	import { buttonClass } from '../ui';
	import type { UpdateStatus } from '../api';

	interface Props {
		status: UpdateStatus;
		busy: boolean;
		progress: number | null;
		progressLabel: string | null;
		oninstall: () => void;
		ondownload: () => void;
		onrelease: () => void;
		ondismiss: () => void;
	}

	let {
		status,
		busy,
		progress,
		progressLabel,
		oninstall,
		ondownload,
		onrelease,
		ondismiss
	}: Props = $props();

	const label = $derived(status.latest_tag ?? status.latest_version ?? 'New version');
	const hasInstaller = $derived(status.install_method !== 'none');
	const progressWidth = $derived(progress == null ? 0 : Math.max(4, Math.min(100, progress)));
	const visible = $derived(
		status.update_available && Boolean(status.latest_tag ?? status.latest_version)
	);
</script>

{#if visible}
	<aside
		role="status"
		aria-live="polite"
		data-update-banner
		class="shrink-0 border-b border-fuchsia-400/20 bg-[linear-gradient(100deg,rgba(139,92,246,0.18),rgba(217,70,239,0.12)_55%,rgba(251,146,60,0.1))] px-3 py-2.5 lg:px-4"
	>
		<div class="flex flex-wrap items-center gap-2.5 lg:gap-3">
			<span
				class="flex h-8 w-8 shrink-0 items-center justify-center rounded-xl border border-fuchsia-300/25 bg-fuchsia-500/15 text-fuchsia-100"
			>
				<Download class="h-4 w-4" />
			</span>
			<div class="min-w-[11rem] flex-1 leading-snug">
				<p class="text-xs font-semibold text-white sm:text-sm">
					Party Player {label} is available
				</p>
				<p class="mt-0.5 text-[11px] text-white/55">
					{#if busy && progressLabel}
						{progressLabel}
					{:else}
						You're on v{status.current_version}.
						{#if hasInstaller}
							Install it directly or open the release page.
						{:else}
							Download the new build from the release page.
						{/if}
					{/if}
				</p>
			</div>
			<div class="flex flex-wrap items-center gap-1.5">
				{#if hasInstaller}
					<button
						type="button"
						class={buttonClass('primary', 'xs')}
						onclick={oninstall}
						disabled={busy}
						data-update-install
					>
						{#if busy}
							<LoaderCircle class="h-3.5 w-3.5 animate-spin" />
							Installing…
						{:else}
							<Download class="h-3.5 w-3.5" />
							Install update
						{/if}
					</button>
				{/if}
				{#if status.download_url}
					<button
						type="button"
						class={buttonClass(hasInstaller ? 'secondary' : 'primary', 'xs')}
						onclick={ondownload}
						disabled={busy}
						data-update-download
					>
						<Download class="h-3.5 w-3.5" />
						{status.download_label ?? 'Download'}
					</button>
				{/if}
				<button
					type="button"
					class={buttonClass('ghost', 'xs')}
					onclick={onrelease}
					disabled={busy}
					data-update-release
				>
					Release notes
				</button>
				<button
					type="button"
					class="flex h-7 w-7 shrink-0 items-center justify-center rounded-full text-white/45 transition hover:bg-white/[0.08] hover:text-white focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
					onclick={ondismiss}
					disabled={busy}
					aria-label="Dismiss update notification"
					title="Later"
					data-update-dismiss
				>
					<X class="h-3.5 w-3.5" />
				</button>
			</div>
		</div>
		{#if busy}
			<div class="mt-2 h-1 overflow-hidden rounded-full bg-white/10" aria-hidden="true">
				<div
					class="bg-accent-gradient h-full rounded-full transition-[width] duration-200"
					style="width: {progressWidth}%"
				></div>
			</div>
		{/if}
	</aside>
{/if}
