<script lang="ts">
	import { List, Radio, Sparkles, Users } from '@lucide/svelte';
	import {
		Avatar,
		NowPlayingBackdrop,
		QualityBadge,
		TrackArtwork,
		WaveformProgress,
		useI18n
	} from '@party-player/ui';
	import { formatDuration, providerLabel } from '@party-player/shared';
	import type { ScreenController } from '../lib/screen-state.svelte';

	let { controller }: { controller: ScreenController } = $props();
	const i18n = useI18n();

	const current = $derived(controller.snapshot?.current_playback ?? null);
	const queue = $derived(controller.snapshot?.pending_proposals ?? []);
	const members = $derived(controller.snapshot?.members ?? []);
	const onlineEntries = $derived.by(() =>
		controller.presence
			.filter((entry) => entry.online)
			.slice()
			.sort((a, b) => {
				if ((a.participant === 'host') !== (b.participant === 'host')) {
					return a.participant === 'host' ? -1 : 1;
				}
				return (a.display_name || '')
					.toLowerCase()
					.localeCompare((b.display_name || '').toLowerCase());
			})
	);
	const onlineCount = $derived(onlineEntries.length);
	const avatarEntries = $derived(onlineEntries.slice(0, 4));
	const moreOnline = $derived(Math.max(0, onlineCount - avatarEntries.length));

	const skip = $derived.by(() => {
		const candidate = controller.snapshot?.skip;
		if (!current || !candidate) return null;
		if (
			candidate.playback_id &&
			current.playback_id &&
			candidate.playback_id !== current.playback_id
		) {
			return null;
		}
		if (!candidate.open && candidate.outcome !== 'passed' && candidate.outcome !== 'rejected') {
			return null;
		}
		return candidate;
	});
	const skipTone = $derived(
		skip?.open ? 'is-open' : skip?.outcome === 'passed' ? 'is-passed' : 'is-rejected'
	);
	const skipLabel = $derived.by(() => {
		if (!skip) return '';
		if (skip.open) {
			const requester = skip.requested_by_name?.trim();
			return requester
				? i18n.t('skip.noticeText', { name: requester })
				: i18n.t('screen.hero.skipOpen');
		}
		return skip.outcome === 'passed'
			? i18n.t('screen.hero.skipPassed')
			: i18n.t('screen.hero.skipRejected');
	});
	const skipNeeded = $derived(Math.max(0, Math.floor((skip?.eligible_voters ?? 0) / 2)) + 1);
	const skipAria = $derived(
		skip
			? i18n.t('screen.hero.skipAria', {
					label: skipLabel,
					yes: skip.yes_votes,
					needed: skipNeeded,
					cast: skip.votes_cast,
					eligible: skip.eligible_voters
				})
			: ''
	);

	const owner = $derived(current?.display_name?.trim() || i18n.t('common.guest'));
	const title = $derived(current?.title?.trim() || i18n.t('common.untitled'));
	const artist = $derived(current?.artist?.trim() || '');
	const providerName = $derived(providerLabel(current?.provider || ''));
	const round = $derived(
		typeof current?.round === 'number' && Number.isFinite(current.round) ? current.round : null
	);
	const likeCount = $derived(
		typeof current?.like_count === 'number' && Number.isFinite(current.like_count)
			? Math.max(0, Math.floor(current.like_count))
			: 0
	);
	const likeAria = $derived(
		likeCount === 1 ? i18n.t('likes.countOne') : i18n.t('likes.countMany', { count: likeCount })
	);
	const hostLabel = $derived.by(() => {
		if (!current) return '';
		const label = controller.snapshot?.host_label?.trim() || i18n.t('common.host');
		if (current.participant === 'host') return label;
		const member = members.find((entry) => entry.participant === current.participant);
		return member?.is_host ? label : '';
	});
	const isLocal = $derived(current?.provider === 'local' || current?.origin === 'folder');

	const audioMode = $derived(controller.audioMode);
	const stateLabel = $derived.by(() => {
		if (!current) return i18n.t('screen.hero.stateIdle');
		if (audioMode === 'playing') return i18n.t('screen.hero.statePlaying');
		if (audioMode === 'paused') return i18n.t('screen.hero.statePaused');
		if (audioMode === 'loading') {
			const prepare = controller.playback?.prepare_progress;
			if (typeof prepare === 'number' && Number.isFinite(prepare)) {
				return i18n.t('screen.hero.statePreparingPercent', {
					percent: Math.round(Math.max(0, Math.min(1, prepare)) * 100)
				});
			}
			return i18n.t('screen.hero.statePreparing');
		}
		return i18n.t('screen.hero.audioIdle');
	});

	const peaks = $derived(controller.currentWaveformPeaks);
	const duration = $derived(controller.playback?.duration_secs ?? null);
	const position = $derived(controller.currentPosition());
	const elapsedLabel = $derived(formatDuration(position, { fallback: '0:00' }));
	const durationLabel = $derived(formatDuration(duration, { fallback: '—' }));
	const progressValueText = $derived(
		duration != null
			? i18n.t('guest.player.elapsedOf', { elapsed: elapsedLabel, duration: durationLabel })
			: elapsedLabel
	);
</script>

<section
	id="now-card"
	class="panel hero {current ? 'has-backdrop' : ''}"
	aria-label={i18n.t('screen.hero.title')}
>
	{#if current}
		<NowPlayingBackdrop
			provider={current.provider}
			sourceId={current.source_id}
			title={current.title}
			class="hero-backdrop"
		/>
	{/if}

	<div class="hero-top">
		<div class="badges">
			<span class="badge badge-fuchsia">
				<Radio aria-hidden="true" />
				{i18n.t('screen.hero.title')}
			</span>
			{#if current}
				{#if round != null}
					<span class="badge">{i18n.t('guest.player.roundLabel', { round })}</span>
				{/if}
				{#if providerName}
					<span class="badge">{providerName}</span>
				{/if}
				{#if likeCount > 0}
					<span class="badge" aria-label={likeAria}>♥ {likeCount}</span>
				{/if}
			{/if}
		</div>
		{#if skip}
			<div class="skip-pill {skipTone}" aria-label={skipAria}>
				<span>{skipLabel}</span>
				<span class="sep" aria-hidden="true">·</span>
				<span class="mono">
					{i18n.t('screen.hero.skipYes', { yes: skip.yes_votes, needed: skipNeeded })}
				</span>
				<span class="sep" aria-hidden="true">·</span>
				<span class="mono">
					{i18n.t('screen.hero.skipVoted', {
						cast: skip.votes_cast,
						eligible: skip.eligible_voters
					})}
				</span>
			</div>
		{/if}
	</div>

	{#if current}
		<div class="hero-body">
			<div class="art">
				<TrackArtwork
					provider={current.provider}
					sourceId={current.source_id}
					{title}
					variant="xl"
					alt={title}
					class="h-full w-full"
					imgClass="rounded-[inherit]"
				/>
			</div>
			<div class="track">
				<p class="eyebrow">{i18n.t('screen.hero.playingEyebrow')}</p>
				<h2 class="title">{title}</h2>
				<div class="track-meta">
					<Avatar name={owner} class="avatar" />
					<span>
						{current.auto_filled
							? i18n.t('screen.hero.autoFilledByLabel')
							: i18n.t('screen.hero.proposedByLabel')}
						<strong>{owner}</strong>
					</span>
					{#if artist}
						<span class="artist-link" aria-label={i18n.t('discovery.openArtistAria', { artist })}>
							{artist}
						</span>
					{/if}
					<span class="track-badges">
						{#if current.cached}
							<span class="track-badge is-cached">{i18n.t('badges.cached')}</span>
						{/if}
						{#if isLocal}
							<span class="track-badge is-local">{i18n.t('badges.local')}</span>
						{/if}
						{#if current.quality}
							<QualityBadge quality={current.quality} compact />
						{/if}
						{#if hostLabel}
							<span class="track-badge is-host" title={hostLabel}>{hostLabel}</span>
						{/if}
					</span>
				</div>
				<div class="progress-wrap">
					<WaveformProgress
						{peaks}
						progress={controller.currentProgress()}
						label={i18n.t('guest.player.waveformLabel')}
						valueText={progressValueText}
						maxBars={160}
						class={peaks.length > 0 ? 'wave' : 'wave-fallback'}
					/>
					<div class="times">
						<span>
							{elapsedLabel} <span class="dim">/</span>
							{durationLabel}
						</span>
						<span class="state-text is-{audioMode}">
							{#if audioMode === 'playing'}
								<span class="eq" aria-hidden="true"><span></span><span></span><span></span></span>
							{:else if audioMode === 'paused'}
								<span class="dot" aria-hidden="true"></span>
							{:else if audioMode === 'loading'}
								<span class="spinner" aria-hidden="true"></span>
							{/if}
							{stateLabel}
						</span>
					</div>
				</div>
			</div>
		</div>
	{:else}
		<div class="hero-empty">
			<div class="empty-orb" aria-hidden="true">
				<Sparkles class="h-7 w-7" />
			</div>
			{#if queue[0]}
				<p class="eyebrow">{i18n.t('screen.hero.smartMixEyebrow')}</p>
				<h2>{i18n.t('screen.hero.idleNext')}</h2>
				<p>
					{i18n.t('screen.hero.idleNextDetail', {
						title: queue[0].title?.trim() || i18n.t('common.untitled'),
						name: queue[0].display_name?.trim() || i18n.t('common.guest')
					})}
				</p>
			{:else}
				<p class="eyebrow">{i18n.t('screen.hero.emptyEyebrow')}</p>
				<h2>{i18n.t('screen.hero.emptyTitle')}</h2>
				<p>{i18n.t('screen.hero.emptyText')}</p>
			{/if}
		</div>
	{/if}

	<div class="hero-footer">
		<div class="footer-left">
			<span class="footer-item">
				<List class="h-3.5 w-3.5" aria-hidden="true" />
				<span>{i18n.t('screen.hero.queued', { count: queue.length })}</span>
			</span>
		</div>
		<div class="footer-right">
			{#if avatarEntries.length > 0}
				<div class="avatar-stack" aria-hidden="true">
					{#each avatarEntries as entry (entry.participant)}
						<Avatar name={entry.display_name || entry.participant} class="avatar" />
					{/each}
					{#if moreOnline > 0}
						<span class="avatar-more">+{moreOnline}</span>
					{/if}
				</div>
			{/if}
			<span class="footer-item">
				<span class="dot dot-online" aria-hidden="true"></span>
				<span>{i18n.t('screen.presence.online', { count: onlineCount })}</span>
			</span>
			<span class="footer-item">
				<Users class="h-3.5 w-3.5" aria-hidden="true" />
				<span>
					{members.length === 1
						? i18n.t('screen.presence.membersOne')
						: i18n.t('screen.presence.membersMany', { count: members.length })}
				</span>
			</span>
		</div>
	</div>
</section>
