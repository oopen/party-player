<script lang="ts">
	import { onMount } from 'svelte';
	import { listen, type UnlistenFn } from '@tauri-apps/api/event';
	import {
		Activity,
		LoaderCircle,
		RadioTower,
		RefreshCw,
		ShieldCheck,
		TriangleExclamationPoint,
		Wifi
	} from '@lucide/svelte';
	import {
		errorMessage,
		getRelayState,
		isUnsupportedCommandError,
		setRelayEnabled,
		type RelayCapabilityMode,
		type RelayConsentState,
		type RelayFamily,
		type RelayLaneView,
		type RelayStateDto
	} from '../api';
	import { t, type MessageKey } from '../i18n';
	import { formatByteSize } from '../library';
	import { ICON_TILE, buttonClass } from '../ui';

	interface Props {
		class?: string;
	}

	let { class: className = '' }: Props = $props();

	const RELAY_EVENT_NAME = 'party://relays';
	const POLL_INTERVAL_MS = 5_000;
	const BADGE_BASE =
		'inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-[10px] font-semibold';

	const FAMILY_KEYS: Record<RelayFamily, MessageKey> = {
		ipv4: 'relay.family.ipv4',
		ipv6: 'relay.family.ipv6'
	};

	const CONSENT_KEYS: Record<RelayConsentState, MessageKey> = {
		none: 'relay.consent.none',
		prompted: 'relay.consent.prompted',
		accepted: 'relay.consent.accepted',
		declined: 'relay.consent.declined',
		revoked: 'relay.consent.revoked'
	};

	const CONSENT_TONES: Record<RelayConsentState, string> = {
		none: 'border-white/10 bg-white/[0.04] text-white/55',
		prompted: 'border-sky-400/25 bg-sky-500/10 text-sky-100',
		accepted: 'border-emerald-400/25 bg-emerald-500/10 text-emerald-100',
		declined: 'border-rose-400/25 bg-rose-500/10 text-rose-100',
		revoked: 'border-rose-400/25 bg-rose-500/10 text-rose-100'
	};

	const CAPABILITY_KEYS: Record<RelayCapabilityMode, MessageKey> = {
		unknown: 'relay.capability.unknown',
		browser: 'relay.capability.browser',
		native_helper: 'relay.capability.nativeHelper',
		unavailable: 'relay.capability.unavailable'
	};

	let relayState = $state<RelayStateDto | null>(null);
	let loading = $state(true);
	let unavailable = $state(false);
	let loadError = $state<string | null>(null);
	let loadErrorDetail = $state<string | null>(null);
	let actionBusy = $state(false);
	let actionError = $state<string | null>(null);
	let actionErrorDetail = $state<string | null>(null);
	let actionNotice = $state<string | null>(null);
	let nowSecs = $state(Math.floor(Date.now() / 1000));

	const enabled = $derived(relayState?.enabled ?? false);
	const phase0Approved = $derived(relayState?.phase0_approved ?? false);
	const masterDetection = $derived(relayState?.master_detection ?? null);
	const masterDetectionError = $derived(sanitizeErrorText(masterDetection?.last_error));
	const masterIpv4Label = $derived(detectionKey(masterDetection?.ipv4));
	const masterIpv6Label = $derived(detectionKey(masterDetection?.ipv6));
	const masterIpv4Detected = $derived(masterDetection?.ipv4 === true);
	const masterIpv6Detected = $derived(masterDetection?.ipv6 === true);
	const queueStats = $derived(relayState?.queue_stats ?? null);
	const lanes = $derived<RelayLaneView[]>(relayState?.devices ?? []);
	const laneCountLabel = $derived(
		lanes.length === 1
			? t('relay.devices.countOne')
			: t('relay.devices.count', { count: lanes.length })
	);
	const minThroughputLabel = $derived(formatThroughput(relayState?.min_throughput_kbps));
	const relayStatusLabel = $derived.by(() => {
		if (actionBusy) {
			return enabled ? t('relay.settings.disabling') : t('relay.settings.enabling');
		}
		return enabled ? t('relay.settings.enabled') : t('relay.settings.disabled');
	});

	let disposed = false;
	let eventUnlisten: UnlistenFn | null = null;
	let pollTimer: ReturnType<typeof setInterval> | null = null;
	let clockTimer: ReturnType<typeof setInterval> | null = null;

	function isRecord(value: unknown): value is Record<string, unknown> {
		return typeof value === 'object' && value !== null && !Array.isArray(value);
	}

	function isFiniteNumber(value: unknown): value is number {
		return typeof value === 'number' && Number.isFinite(value);
	}

	function isRelayFamily(value: unknown): value is RelayFamily {
		return value === 'ipv4' || value === 'ipv6';
	}

	function isRelayConsentState(value: unknown): value is RelayConsentState {
		return (
			value === 'none' ||
			value === 'prompted' ||
			value === 'accepted' ||
			value === 'declined' ||
			value === 'revoked'
		);
	}

	function isRelayCapabilityMode(value: unknown): value is RelayCapabilityMode {
		return (
			value === 'unknown' ||
			value === 'browser' ||
			value === 'native_helper' ||
			value === 'unavailable'
		);
	}

	function isRelayLaneView(value: unknown): value is RelayLaneView {
		if (!isRecord(value)) return false;
		return (
			typeof value.participant === 'string' &&
			typeof value.display_name === 'string' &&
			isRelayFamily(value.family) &&
			isRelayConsentState(value.consent) &&
			isFiniteNumber(value.throughput_kbps) &&
			isFiniteNumber(value.rtt_ms) &&
			typeof value.probe_ok === 'boolean' &&
			typeof value.eligible === 'boolean' &&
			typeof value.prompt_eligible === 'boolean' &&
			isRelayCapabilityMode(value.capability_mode) &&
			isFiniteNumber(value.active_jobs) &&
			isFiniteNumber(value.bytes_relayed) &&
			isFiniteNumber(value.failures) &&
			typeof value.paused === 'boolean' &&
			typeof value.hidden === 'boolean' &&
			typeof value.metered === 'boolean' &&
			typeof value.low_battery === 'boolean' &&
			isFiniteNumber(value.last_heartbeat_secs)
		);
	}

	/** Keeps only the documented privacy-safe lane fields from an event or command payload. */
	function pickRelayLane(lane: RelayLaneView): RelayLaneView {
		return {
			participant: lane.participant,
			display_name: lane.display_name,
			family: lane.family,
			consent: lane.consent,
			throughput_kbps: lane.throughput_kbps,
			rtt_ms: lane.rtt_ms,
			probe_ok: lane.probe_ok,
			eligible: lane.eligible,
			prompt_eligible: lane.prompt_eligible,
			capability_mode: lane.capability_mode,
			active_jobs: lane.active_jobs,
			bytes_relayed: lane.bytes_relayed,
			failures: lane.failures,
			paused: lane.paused,
			hidden: lane.hidden,
			metered: lane.metered,
			low_battery: lane.low_battery,
			last_heartbeat_secs: lane.last_heartbeat_secs
		};
	}

	/** Defensively validates relay payloads from commands and `party://relays`. */
	function normalizeRelayState(raw: unknown): RelayStateDto | null {
		if (!isRecord(raw)) return null;
		const rawEnabled = raw.enabled;
		const rawPhase0Approved = raw.phase0_approved;
		const rawPartyInstanceId = raw.party_instance_id;
		const rawMinThroughput = raw.min_throughput_kbps;
		const rawDetection = raw.master_detection;
		const rawDevices = raw.devices;
		const rawQueue = raw.queue_stats;

		if (
			typeof rawEnabled !== 'boolean' ||
			typeof rawPhase0Approved !== 'boolean' ||
			typeof rawPartyInstanceId !== 'string' ||
			!isFiniteNumber(rawMinThroughput) ||
			!isRecord(rawDetection) ||
			!Array.isArray(rawDevices) ||
			!isRecord(rawQueue)
		) {
			return null;
		}

		const detectionIpv4 = rawDetection.ipv4;
		const detectionIpv6 = rawDetection.ipv6;
		const detectionError = rawDetection.last_error;
		const queueActiveJobs = rawQueue.active_jobs;
		const queueBytesRelayed = rawQueue.bytes_relayed;
		const queueFailures = rawQueue.failures;
		const detectionErrorValid =
			detectionError === null || detectionError === undefined || typeof detectionError === 'string';

		if (
			typeof detectionIpv4 !== 'boolean' ||
			typeof detectionIpv6 !== 'boolean' ||
			!detectionErrorValid ||
			!isFiniteNumber(queueActiveJobs) ||
			!isFiniteNumber(queueBytesRelayed) ||
			!isFiniteNumber(queueFailures)
		) {
			return null;
		}

		const devices: RelayLaneView[] = [];
		for (const lane of rawDevices) {
			if (isRelayLaneView(lane)) devices.push(pickRelayLane(lane));
		}

		return {
			enabled: rawEnabled,
			phase0_approved: rawPhase0Approved,
			party_instance_id: rawPartyInstanceId,
			min_throughput_kbps: rawMinThroughput,
			master_detection: {
				ipv4: detectionIpv4,
				ipv6: detectionIpv6,
				last_error: typeof detectionError === 'string' ? detectionError : null
			},
			devices,
			queue_stats: {
				active_jobs: queueActiveJobs,
				bytes_relayed: queueBytesRelayed,
				failures: queueFailures
			}
		};
	}

	function cleanLabel(value: unknown, maxLength = 80): string {
		if (typeof value !== 'string') return '';
		const cleaned = value
			.replace(/[\u0000-\u001f\u007f-\u009f]/g, ' ')
			.replace(/\s+/g, ' ')
			.trim();
		if (!cleaned) return '';
		return cleaned.length > maxLength ? `${cleaned.slice(0, maxLength - 1)}…` : cleaned;
	}

	function redactNetworkIdentifiers(text: string): string {
		const marker = t('relay.common.redacted');
		return text
			.replace(/\b(?:\d{1,3}\.){3}\d{1,3}\b/g, marker)
			.replace(/\b(?:[0-9a-fA-F]{1,4}:){2,7}[0-9a-fA-F]{0,4}\b/g, marker)
			.replace(/\b[0-9a-fA-F]{32,}\b/g, marker);
	}

	function sanitizeErrorText(value: unknown, maxLength = 220): string | null {
		if (typeof value !== 'string') return null;
		const cleaned = redactNetworkIdentifiers(
			value
				.replace(/[\u0000-\u001f\u007f-\u009f]/g, ' ')
				.replace(/\s+/g, ' ')
				.trim()
		);
		if (!cleaned) return null;
		return cleaned.length > maxLength ? `${cleaned.slice(0, maxLength - 1)}…` : cleaned;
	}

	function detectionKey(value: boolean | null | undefined): MessageKey {
		if (value === true) return 'relay.detection.detected';
		if (value === false) return 'relay.detection.notDetected';
		return 'relay.detection.unknown';
	}

	function formatThroughput(kbps: number | null | undefined): string {
		if (typeof kbps !== 'number' || !Number.isFinite(kbps) || kbps < 0) return '—';
		if (kbps >= 1000) {
			return t('relay.throughput.mbps', { value: (kbps / 1000).toFixed(1) });
		}
		return t('relay.throughput.kbps', { value: Math.round(kbps) });
	}

	function formatRtt(ms: number | null | undefined): string {
		if (typeof ms !== 'number' || !Number.isFinite(ms) || ms < 0) return '—';
		return t('relay.throughput.rttMs', { value: Math.round(ms) });
	}

	function formatCount(value: number | null | undefined): string {
		if (typeof value !== 'number' || !Number.isFinite(value) || value < 0) return '0';
		return String(Math.round(value));
	}

	function formatHeartbeat(value: number, now: number): string {
		if (!Number.isFinite(value) || value <= 0) return t('relay.devices.heartbeatNever');
		// The backend reports Unix seconds; tolerate elapsed-seconds payloads too.
		const age = value >= 1_000_000_000 ? Math.max(0, now - value) : value;
		const whole = Math.floor(age);
		if (whole < 5) return t('relay.devices.heartbeatNow');
		if (whole < 60) return t('relay.devices.heartbeatSeconds', { seconds: whole });
		const minutes = Math.floor(whole / 60);
		if (minutes < 60) return t('relay.devices.heartbeatMinutes', { minutes });
		return t('relay.devices.heartbeatHours', { hours: Math.floor(minutes / 60) });
	}

	function stopPolling() {
		if (pollTimer !== null) {
			clearInterval(pollTimer);
			pollTimer = null;
		}
	}

	function startPolling() {
		if (disposed || pollTimer !== null) return;
		pollTimer = setInterval(() => {
			void refreshQuietly();
		}, POLL_INTERVAL_MS);
	}

	async function refreshQuietly() {
		if (disposed || actionBusy) return;
		try {
			const raw = await getRelayState();
			if (disposed || actionBusy) return;
			const next = normalizeRelayState(raw);
			if (!next) return;
			relayState = next;
			unavailable = false;
			loadError = null;
			loadErrorDetail = null;
		} catch {
			// Background refreshes keep the last known state on transient failures.
		}
	}

	async function setupEventStream() {
		if (disposed || eventUnlisten !== null) return;
		try {
			const unlisten = await listen<unknown>(RELAY_EVENT_NAME, (event) => {
				if (disposed) return;
				const next = normalizeRelayState(event.payload);
				if (!next) {
					void refreshQuietly();
					return;
				}
				relayState = next;
				unavailable = false;
				loadError = null;
				loadErrorDetail = null;
			});
			if (disposed) {
				unlisten();
				return;
			}
			eventUnlisten = unlisten;
		} catch {
			if (disposed) return;
			startPolling();
		}
	}

	async function fetchState(): Promise<boolean> {
		try {
			const raw = await getRelayState();
			if (disposed) return false;
			const next = normalizeRelayState(raw);
			if (!next) {
				loadError = t('relay.settings.invalidState');
				loadErrorDetail = null;
				return false;
			}
			relayState = next;
			unavailable = false;
			loadError = null;
			loadErrorDetail = null;
			return true;
		} catch (error) {
			if (disposed) return false;
			if (isUnsupportedCommandError(error)) {
				unavailable = true;
				relayState = null;
				loadError = null;
				loadErrorDetail = null;
				return false;
			}
			loadError = t('relay.settings.loadError');
			loadErrorDetail = sanitizeErrorText(errorMessage(error), 180);
			return false;
		}
	}

	async function initialize() {
		loading = true;
		const ok = await fetchState();
		if (disposed) return;
		loading = false;
		if (!ok) return;
		startPolling();
		await setupEventStream();
	}

	async function retryLoad() {
		if (loading) return;
		loading = true;
		loadError = null;
		loadErrorDetail = null;
		const ok = await fetchState();
		if (disposed) return;
		loading = false;
		if (ok) {
			startPolling();
			await setupEventStream();
		}
	}

	async function updateRelayEnabled(nextEnabled: boolean) {
		if (!relayState || actionBusy || unavailable) return;
		actionBusy = true;
		actionError = null;
		actionErrorDetail = null;
		actionNotice = null;
		try {
			const raw = await setRelayEnabled(nextEnabled);
			if (disposed) return;
			const next = normalizeRelayState(raw);
			if (!next) {
				actionError = t('relay.settings.invalidState');
				return;
			}
			relayState = next;
			unavailable = false;
			loadError = null;
			loadErrorDetail = null;
			actionNotice = next.enabled
				? t('relay.settings.enabledNotice')
				: t('relay.settings.disabledNotice');
		} catch (error) {
			if (disposed) return;
			actionError = t('relay.settings.updateError');
			actionErrorDetail = sanitizeErrorText(errorMessage(error), 180);
		} finally {
			actionBusy = false;
		}
	}

	onMount(() => {
		disposed = false;
		nowSecs = Math.floor(Date.now() / 1000);
		clockTimer = setInterval(() => {
			nowSecs = Math.floor(Date.now() / 1000);
		}, 30_000);
		void initialize();
		return () => {
			disposed = true;
			stopPolling();
			if (clockTimer !== null) {
				clearInterval(clockTimer);
				clockTimer = null;
			}
			if (eventUnlisten !== null) {
				eventUnlisten();
				eventUnlisten = null;
			}
		};
	});
</script>

<section
	aria-labelledby="settings-relay-title"
	data-relay-panel
	class="panel rounded-3xl p-3.5 sm:rounded-[28px] sm:p-5 lg:p-6 {className}"
>
	<div class="flex flex-wrap items-start justify-between gap-3">
		<div class="flex min-w-0 items-start gap-2.5 sm:gap-3">
			<span class="{ICON_TILE} text-fuchsia-200">
				<RadioTower class="h-5 w-5" aria-hidden="true" />
			</span>
			<div class="min-w-0">
				<div class="flex flex-wrap items-center gap-2">
					<h3
						id="settings-relay-title"
						class="text-[15px] font-extrabold tracking-tight text-white sm:text-base"
					>
						{t('relay.settings.title')}
					</h3>
					{#if relayState}
						{#if phase0Approved}
							<span class="{BADGE_BASE} border-emerald-400/25 bg-emerald-500/10 text-emerald-100">
								{t('relay.phase0.approved')}
							</span>
						{:else}
							<span class="{BADGE_BASE} border-amber-300/30 bg-amber-400/10 text-amber-100">
								{t('relay.phase0.badge')}
							</span>
						{/if}
					{/if}
				</div>
				<p class="mt-0.5 text-[11px] leading-relaxed text-white/45 sm:text-xs">
					{t('relay.settings.subtitle')}
				</p>
			</div>
		</div>
	</div>

	{#if loading && !relayState}
		<div
			class="mt-3 flex items-center gap-2 rounded-2xl border border-white/[0.06] bg-white/[0.02] px-3 py-2.5 sm:mt-4"
			role="status"
			aria-live="polite"
		>
			<LoaderCircle class="h-4 w-4 shrink-0 animate-spin text-fuchsia-200" aria-hidden="true" />
			<span class="text-xs text-white/60">{t('relay.settings.loading')}</span>
		</div>
	{:else if unavailable}
		<div
			class="mt-3 rounded-2xl border border-white/[0.06] bg-white/[0.02] px-3 py-2.5 sm:mt-4 sm:px-3.5"
			role="status"
		>
			<p class="text-xs font-semibold text-white/80">{t('relay.settings.unavailable')}</p>
			<p class="mt-0.5 text-[11px] leading-relaxed text-white/45">
				{t('relay.settings.unavailableHint')}
			</p>
		</div>
	{:else if !relayState}
		<div
			class="mt-3 rounded-2xl border border-rose-400/25 bg-rose-500/[0.1] px-3 py-2.5 text-xs leading-relaxed text-rose-100 sm:mt-4"
			role="alert"
		>
			<div class="flex items-start gap-2">
				<TriangleExclamationPoint class="mt-0.5 h-4 w-4 shrink-0" aria-hidden="true" />
				<div class="min-w-0">
					<p class="font-semibold">{loadError ?? t('relay.settings.loadError')}</p>
					{#if loadErrorDetail}
						<p class="mt-0.5 text-[11px] break-words text-rose-100/75">{loadErrorDetail}</p>
					{/if}
				</div>
			</div>
			<button
				type="button"
				class={buttonClass('secondary', 'sm', 'mt-2.5')}
				onclick={() => void retryLoad()}
			>
				<RefreshCw class="h-3.5 w-3.5" aria-hidden="true" />
				{t('relay.settings.retry')}
			</button>
		</div>
	{:else}
		<div class="mt-3 space-y-2.5 sm:mt-4 sm:space-y-3">
			{#if !phase0Approved}
				<div
					class="flex items-start gap-2.5 rounded-2xl border border-amber-400/25 bg-amber-400/10 px-3 py-2.5 text-amber-50 sm:px-3.5"
					role="note"
				>
					<TriangleExclamationPoint
						class="mt-0.5 h-4 w-4 shrink-0 text-amber-200"
						aria-hidden="true"
					/>
					<div class="min-w-0">
						<p class="text-xs font-semibold">{t('relay.phase0.title')}</p>
						<p class="mt-0.5 text-[11px] leading-relaxed text-amber-50/80">
							{t('relay.phase0.body')}
						</p>
					</div>
				</div>
			{/if}

			<!-- Host enable/disable -->
			<div class="rounded-2xl border border-white/[0.06] bg-white/[0.02] p-3 sm:p-3.5">
				<div class="flex flex-wrap items-center justify-between gap-3">
					<div class="min-w-0">
						<div class="flex flex-wrap items-center gap-1.5">
							<p class="text-sm font-semibold text-white/90">
								{t('relay.settings.toggle')}
							</p>
							<span
								class="{BADGE_BASE} {enabled
									? 'border-emerald-400/25 bg-emerald-500/10 text-emerald-100'
									: 'border-white/10 bg-white/[0.04] text-white/55'}"
							>
								{relayStatusLabel}
							</span>
							{#if !enabled}
								<span class="{BADGE_BASE} border-white/10 bg-white/[0.03] text-white/45">
									{t('relay.settings.defaultOff')}
								</span>
							{/if}
						</div>
						<p class="mt-0.5 text-[11px] leading-relaxed text-white/45 sm:text-xs">
							{t('relay.settings.toggleHint')}
						</p>
					</div>
					<div class="flex shrink-0 items-center gap-2">
						{#if actionBusy}
							<LoaderCircle class="h-4 w-4 animate-spin text-fuchsia-200" aria-hidden="true" />
						{/if}
						<button
							type="button"
							role="switch"
							aria-checked={enabled}
							aria-label={t('relay.settings.toggle')}
							aria-busy={actionBusy}
							class="relative h-7 w-12 shrink-0 rounded-full border transition focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none disabled:opacity-50 {enabled
								? 'border-emerald-300/30 bg-emerald-400/30'
								: 'border-white/10 bg-white/[0.06]'}"
							disabled={actionBusy || unavailable}
							title={t('relay.settings.toggle')}
							onclick={() => void updateRelayEnabled(!enabled)}
						>
							<span
								class="absolute top-1/2 h-5 w-5 -translate-y-1/2 rounded-full bg-white shadow transition-all {enabled
									? 'left-6'
									: 'left-1'}"
							></span>
						</button>
					</div>
				</div>
				{#if actionError}
					<p role="alert" class="mt-2 text-[11px] leading-relaxed text-rose-100/85">
						{actionError}
						{#if actionErrorDetail}
							<span class="mt-0.5 block break-words text-rose-100/65">
								{actionErrorDetail}
							</span>
						{/if}
					</p>
				{/if}
				{#if actionNotice}
					<p role="status" class="mt-2 text-[11px] leading-relaxed text-emerald-100/85">
						{actionNotice}
					</p>
				{/if}
			</div>

			<!-- Master detection and relay queue stats -->
			<div class="grid gap-2 sm:grid-cols-2 sm:gap-3">
				<div class="rounded-2xl border border-white/[0.06] bg-white/[0.02] p-3 sm:p-3.5">
					<div class="flex items-start gap-2">
						<Wifi class="mt-0.5 h-3.5 w-3.5 shrink-0 text-fuchsia-200/80" aria-hidden="true" />
						<div class="min-w-0">
							<p class="text-xs font-semibold text-white/85">
								{t('relay.detection.title')}
							</p>
							<p class="mt-0.5 text-[10.5px] leading-relaxed text-white/40">
								{t('relay.detection.subtitle')}
							</p>
						</div>
					</div>
					<div class="mt-2.5 grid grid-cols-2 gap-2">
						<div class="rounded-xl border border-white/[0.06] bg-black/15 px-2.5 py-2">
							<p class="text-[9.5px] font-semibold tracking-[0.14em] text-white/35 uppercase">
								{t('relay.detection.ipv4')}
							</p>
							<p
								class="mt-0.5 flex items-center gap-1.5 text-xs font-semibold {masterIpv4Detected
									? 'text-emerald-100'
									: 'text-white/55'}"
							>
								<span
									class="h-1.5 w-1.5 shrink-0 rounded-full {masterIpv4Detected
										? 'bg-emerald-400'
										: 'bg-white/25'}"
								></span>
								{t(masterIpv4Label)}
							</p>
						</div>
						<div class="rounded-xl border border-white/[0.06] bg-black/15 px-2.5 py-2">
							<p class="text-[9.5px] font-semibold tracking-[0.14em] text-white/35 uppercase">
								{t('relay.detection.ipv6')}
							</p>
							<p
								class="mt-0.5 flex items-center gap-1.5 text-xs font-semibold {masterIpv6Detected
									? 'text-emerald-100'
									: 'text-white/55'}"
							>
								<span
									class="h-1.5 w-1.5 shrink-0 rounded-full {masterIpv6Detected
										? 'bg-emerald-400'
										: 'bg-white/25'}"
								></span>
								{t(masterIpv6Label)}
							</p>
						</div>
					</div>
					{#if masterDetectionError}
						<p class="mt-2 text-[10.5px] leading-relaxed break-words text-amber-100/80">
							{t('relay.detection.lastError', { error: masterDetectionError })}
						</p>
					{/if}
				</div>

				<div class="rounded-2xl border border-white/[0.06] bg-white/[0.02] p-3 sm:p-3.5">
					<div class="flex items-start gap-2">
						<Activity class="mt-0.5 h-3.5 w-3.5 shrink-0 text-fuchsia-200/80" aria-hidden="true" />
						<div class="min-w-0">
							<p class="text-xs font-semibold text-white/85">{t('relay.queue.title')}</p>
							<p class="mt-0.5 text-[10.5px] leading-relaxed text-white/40">
								{t('relay.queue.subtitle')}
							</p>
						</div>
					</div>
					<dl class="mt-2.5 grid grid-cols-2 gap-2">
						<div class="rounded-xl border border-white/[0.06] bg-black/15 px-2.5 py-2">
							<dt class="text-[9.5px] font-semibold tracking-[0.14em] text-white/35 uppercase">
								{t('relay.queue.activeJobs')}
							</dt>
							<dd class="mt-0.5 font-mono text-xs font-semibold text-white/85 tabular-nums">
								{formatCount(queueStats?.active_jobs)}
							</dd>
						</div>
						<div class="rounded-xl border border-white/[0.06] bg-black/15 px-2.5 py-2">
							<dt class="text-[9.5px] font-semibold tracking-[0.14em] text-white/35 uppercase">
								{t('relay.queue.bytesRelayed')}
							</dt>
							<dd class="mt-0.5 font-mono text-xs font-semibold text-white/85 tabular-nums">
								{formatByteSize(queueStats?.bytes_relayed, '0 B')}
							</dd>
						</div>
						<div class="rounded-xl border border-white/[0.06] bg-black/15 px-2.5 py-2">
							<dt class="text-[9.5px] font-semibold tracking-[0.14em] text-white/35 uppercase">
								{t('relay.queue.failures')}
							</dt>
							<dd class="mt-0.5 font-mono text-xs font-semibold text-white/85 tabular-nums">
								{formatCount(queueStats?.failures)}
							</dd>
						</div>
						<div class="rounded-xl border border-white/[0.06] bg-black/15 px-2.5 py-2">
							<dt class="text-[9.5px] font-semibold tracking-[0.14em] text-white/35 uppercase">
								{t('relay.queue.minThroughput')}
							</dt>
							<dd class="mt-0.5 font-mono text-xs font-semibold text-white/85 tabular-nums">
								{minThroughputLabel}
							</dd>
						</div>
					</dl>
					<p class="mt-2 text-[10.5px] leading-relaxed text-white/40">
						{t('relay.queue.minThroughputHint')}
					</p>
				</div>
			</div>

			<!-- Devices and lanes -->
			<div class="rounded-2xl border border-white/[0.06] bg-white/[0.02] p-3 sm:p-3.5">
				<div class="flex flex-wrap items-center justify-between gap-2">
					<h4 class="text-xs font-semibold text-white/85">{t('relay.devices.title')}</h4>
					<span class="{BADGE_BASE} border-white/10 bg-white/[0.04] text-white/55">
						{laneCountLabel}
					</span>
				</div>

				{#if lanes.length === 0}
					<div
						class="mt-2.5 flex flex-col items-center justify-center rounded-2xl border border-dashed border-white/10 px-3 py-5 text-center"
					>
						<span
							class="flex h-9 w-9 items-center justify-center rounded-xl border border-white/[0.07] bg-white/[0.04] text-white/45"
						>
							<RadioTower class="h-4 w-4" aria-hidden="true" />
						</span>
						<p class="mt-2 text-xs font-semibold text-white/70">
							{t('relay.devices.empty')}
						</p>
						<p class="mt-0.5 max-w-md text-[10.5px] leading-relaxed text-white/40">
							{t('relay.devices.emptyHint')}
						</p>
					</div>
				{:else}
					<ul class="mt-2.5 space-y-2">
						{#each lanes as lane, index (`${lane.participant}\u0000${lane.family}\u0000${index}`)}
							{@const participant = cleanLabel(lane.participant)}
							{@const displayName =
								cleanLabel(lane.display_name) || participant || t('relay.devices.unknownDevice')}
							{@const consentTone = CONSENT_TONES[lane.consent] ?? CONSENT_TONES.none}
							<li class="rounded-2xl border border-white/[0.06] bg-black/15 p-3">
								<div class="flex flex-wrap items-start justify-between gap-2">
									<div class="min-w-0">
										<div class="flex flex-wrap items-center gap-1.5">
											<span class="truncate text-sm font-semibold text-white/90">
												{displayName}
											</span>
											<span class="{BADGE_BASE} border-white/10 bg-white/[0.05] text-white/65">
												{t(FAMILY_KEYS[lane.family])}
											</span>
											<span class="{BADGE_BASE} {consentTone}">
												{t(CONSENT_KEYS[lane.consent])}
											</span>
											{#if lane.paused}
												<span
													class="{BADGE_BASE} border-amber-300/25 bg-amber-400/10 text-amber-100"
												>
													{t('relay.badge.paused')}
												</span>
											{/if}
											{#if lane.hidden}
												<span class="{BADGE_BASE} border-white/10 bg-white/[0.05] text-white/60">
													{t('relay.badge.hidden')}
												</span>
											{/if}
											{#if lane.metered}
												<span
													class="{BADGE_BASE} border-amber-300/25 bg-amber-400/10 text-amber-100"
												>
													{t('relay.badge.metered')}
												</span>
											{/if}
											{#if lane.low_battery}
												<span
													class="{BADGE_BASE} border-amber-300/25 bg-amber-400/10 text-amber-100"
												>
													{t('relay.badge.lowBattery')}
												</span>
											{/if}
										</div>
										{#if participant && participant !== displayName}
											<p
												class="mt-0.5 truncate font-mono text-[10px] text-white/35"
												title={participant}
											>
												{t('relay.devices.participantLabel', { participant })}
											</p>
										{/if}
									</div>
									<div class="shrink-0 text-right">
										<p class="font-mono text-xs font-semibold text-white/85 tabular-nums">
											{formatThroughput(lane.throughput_kbps)}
										</p>
										<p class="mt-0.5 text-[10px] text-white/40 tabular-nums">
											{t('relay.devices.rttLabel', { value: formatRtt(lane.rtt_ms) })}
										</p>
									</div>
								</div>
								<div
									class="mt-2 flex flex-wrap items-center gap-x-3 gap-y-1 border-t border-white/[0.05] pt-2 text-[10.5px] text-white/50"
								>
									<span class={lane.probe_ok ? 'text-emerald-200/80' : 'text-amber-100/75'}>
										{lane.probe_ok ? t('relay.probe.ok') : t('relay.probe.failed')}
									</span>
									<span class={lane.eligible ? 'text-emerald-200/80' : 'text-white/40'}>
										{lane.eligible ? t('relay.devices.eligible') : t('relay.devices.notEligible')}
									</span>
									{#if lane.prompt_eligible}
										<span class="text-sky-200/80">{t('relay.devices.promptEligible')}</span>
									{/if}
									<span>
										{t('relay.devices.capabilityLabel', {
											mode: t(CAPABILITY_KEYS[lane.capability_mode])
										})}
									</span>
									<span>
										{t('relay.devices.activeJobsLabel', {
											count: formatCount(lane.active_jobs)
										})}
									</span>
									<span>
										{t('relay.devices.bytesRelayedLabel', {
											value: formatByteSize(lane.bytes_relayed, '0 B')
										})}
									</span>
									<span>
										{t('relay.devices.failuresLabel', {
											count: formatCount(lane.failures)
										})}
									</span>
									<span>
										{t('relay.devices.lastHeartbeatLabel', {
											value: formatHeartbeat(lane.last_heartbeat_secs, nowSecs)
										})}
									</span>
								</div>
							</li>
						{/each}
					</ul>
				{/if}
			</div>

			<p
				class="flex items-start gap-2 rounded-2xl border border-white/[0.05] bg-white/[0.015] px-3 py-2.5 text-[10.5px] leading-relaxed text-white/40 sm:px-3.5"
			>
				<ShieldCheck class="mt-0.5 h-3.5 w-3.5 shrink-0 text-emerald-200/60" aria-hidden="true" />
				<span>{t('relay.privacy.note')}</span>
			</p>
		</div>
	{/if}
</section>
