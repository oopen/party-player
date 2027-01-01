import { describe, expect, it, vi } from 'vitest';
import {
	canDisplaySupportPrompt,
	formatSupportDate,
	loadFundingData,
	normalizeSupportPromptState,
	openExternalUrl,
	parseContributors,
	parseFundingConfig,
	parseSupporters,
	safeExternalUrl,
	validateChannelUrl,
	validateSupporterUrl
} from './funding';

describe('bundled funding data', () => {
	it('loads the embedded GitHub Sponsors configuration without network access', () => {
		const fetchSpy = vi.fn(() => {
			throw new Error('unexpected network request');
		});
		vi.stubGlobal('fetch', fetchSpy);
		try {
			const data = loadFundingData();
			expect(data.schemaVersion).toBe(1);
			expect(data.channels).toHaveLength(1);
			expect(data.channels[0]).toMatchObject({
				id: 'github_sponsors',
				username: 'oopen',
				url: 'https://github.com/sponsors/oopen'
			});
			expect(data.configured).toBe(true);
			expect(data.contributors).toEqual([]);
			expect(data.supporters).toEqual([]);
			expect(data.configUpdatedAt).toBe('2026-12-31T00:00:00Z');
			expect(data.supportersUpdatedAt).toBe('2026-12-29T00:00:00Z');
			expect(fetchSpy).not.toHaveBeenCalled();
		} finally {
			vi.unstubAllGlobals();
		}
	});

	it('omits disabled, placeholder and unconfigured channels while keeping valid ones', () => {
		const pending = parseFundingConfig({
			schema_version: 1,
			updated_at: '2026-12-29',
			channels: [
				{ id: 'github_sponsors', enabled: false, username: null, url: null },
				{
					id: 'ko_fi',
					enabled: true,
					username: 'your_username',
					url: 'https://ko-fi.com/your_username'
				},
				{
					id: 'liberapay',
					enabled: true,
					username: 'TODO',
					url: 'https://liberapay.com/TODO'
				},
				{ id: 'open_collective', enabled: true, username: null, url: null },
				{
					id: 'buy_me_a_coffee',
					enabled: true,
					username: 'fixtureuser',
					url: 'https://example.com/fixtureuser'
				}
			]
		});
		expect(pending.valid).toBe(true);
		expect(pending.channels).toEqual([]);
		expect(pending.configured).toBe(false);
		expect(pending.updatedAt).toBe('2026-12-29');

		const configured = parseFundingConfig({
			schema_version: 1,
			updated_at: '2026-12-29T00:00:00Z',
			channels: [
				{
					id: 'liberapay',
					enabled: false,
					username: null,
					url: null
				},
				{
					id: 'github_sponsors',
					enabled: true,
					username: 'fixtureuser',
					url: 'https://github.com/sponsors/fixtureuser'
				},
				{
					id: 'ko_fi',
					enabled: true,
					username: 'fixtureuser',
					url: 'https://ko-fi.com/fixtureuser/'
				},
				{
					id: 'open_collective',
					enabled: true,
					username: 'fixture-project',
					url: 'https://opencollective.com/fixture-project'
				}
			]
		});
		expect(configured.valid).toBe(true);
		expect(configured.configured).toBe(true);
		expect(configured.channels.map((channel) => channel.id)).toEqual([
			'github_sponsors',
			'ko_fi',
			'open_collective'
		]);
		expect(configured.channels[0].url).toBe('https://github.com/sponsors/fixtureuser');
		expect(configured.channels[1].url).toBe('https://ko-fi.com/fixtureuser');
	});

	it('drops entries with privacy fields, mismatched usernames or duplicate ids', () => {
		const parsed = parseFundingConfig({
			schema_version: 1,
			updated_at: '2026-12-29T00:00:00Z',
			channels: [
				{
					id: 'github_sponsors',
					enabled: true,
					username: 'fixtureuser',
					url: 'https://github.com/sponsors/fixtureuser',
					email: 'private@example.org'
				},
				{
					id: 'liberapay',
					enabled: true,
					username: 'other',
					url: 'https://liberapay.com/fixtureuser'
				},
				{
					id: 'github_sponsors',
					enabled: true,
					username: 'fixtureuser',
					url: 'https://github.com/sponsors/fixtureuser'
				},
				{
					id: 'github_sponsors',
					enabled: true,
					username: 'fixtureuser',
					url: 'https://github.com/sponsors/fixtureuser'
				}
			]
		});
		expect(parsed.valid).toBe(true);
		expect(parsed.channels.map((channel) => channel.id)).toEqual(['github_sponsors']);
	});
});

describe('schema and URL validation', () => {
	it('rejects malformed funding config roots', () => {
		for (const candidate of [
			null,
			[],
			{ schema_version: 2, channels: [] },
			{ schema_version: 1, channels: 'nope' },
			{ schema_version: 1, channels: [], extra: true },
			{ schema_version: 1, updated_at: 'not-a-date', channels: [] }
		]) {
			const parsed = parseFundingConfig(candidate);
			expect(parsed.valid).toBe(false);
			expect(parsed.channels).toEqual([]);
		}
	});

	it('enforces provider hosts, HTTPS and safe paths for channel URLs', () => {
		const githubChannel = validateChannelUrl(
			'github_sponsors',
			'https://github.com/sponsors/fixtureuser'
		);
		expect(githubChannel).toEqual({
			ok: true,
			url: 'https://github.com/sponsors/fixtureuser',
			host: 'github.com',
			username: 'fixtureuser'
		});
		expect(validateChannelUrl('ko_fi', 'https://ko-fi.com/fixtureuser')).toMatchObject({
			ok: true,
			url: 'https://ko-fi.com/fixtureuser'
		});
		expect(validateChannelUrl('liberapay', 'https://liberapay.com/fixtureuser')).toMatchObject({
			ok: true,
			url: 'https://liberapay.com/fixtureuser'
		});
		expect(
			validateChannelUrl('open_collective', 'https://opencollective.com/fixture-project')
		).toMatchObject({ ok: true, url: 'https://opencollective.com/fixture-project' });
		expect(
			validateChannelUrl('buy_me_a_coffee', 'https://buymeacoffee.com/fixtureuser')
		).toMatchObject({ ok: true, url: 'https://buymeacoffee.com/fixtureuser' });

		for (const [channelId, url] of [
			['github_sponsors', 'http://github.com/sponsors/fixtureuser'],
			['github_sponsors', 'https://github.com.evil.test/sponsors/fixtureuser'],
			['github_sponsors', 'https://github.com/sponsors/username'],
			['github_sponsors', 'https://github.com/sponsors/TODO'],
			['github_sponsors', 'https://github.com/sponsors/fixtureuser?ref=x'],
			['github_sponsors', 'https://github.com/sponsors/fixtureuser#top'],
			['github_sponsors', 'https://user:pass@github.com/sponsors/fixtureuser'],
			['github_sponsors', 'https://github.com:443/sponsors/fixtureuser'],
			['github_sponsors', 'https://github.com/sponsors/'],
			['liberapay', 'https://example.com/fixtureuser'],
			['ko_fi', 'https://ko-fi.com/localhost'],
			['unknown', 'https://github.com/sponsors/fixtureuser']
		]) {
			expect(validateChannelUrl(channelId, url).ok, `${channelId} ${url}`).toBe(false);
		}
	});

	it('validates supporter profile links against their platform hosts', () => {
		expect(
			validateSupporterUrl('github_sponsors', 'https://github.com/sponsors/fixtureuser')
		).toMatchObject({
			ok: true,
			url: 'https://github.com/fixtureuser'
		});
		const githubProfile = validateSupporterUrl('github_sponsors', 'https://github.com/fixtureuser');
		expect(githubProfile).toMatchObject({
			ok: true,
			url: 'https://github.com/fixtureuser'
		});
		expect(validateSupporterUrl('liberapay', 'https://liberapay.com/fixtureuser')).toMatchObject({
			ok: true,
			url: 'https://liberapay.com/fixtureuser'
		});
		expect(
			validateSupporterUrl('open_collective', 'https://opencollective.com/fixture-project')
		).toMatchObject({
			ok: true,
			url: 'https://opencollective.com/fixture-project'
		});

		for (const [platform, url] of [
			['github_sponsors', 'https://gitlab.com/fixtureuser'],
			['github_sponsors', 'https://github.com/sponsors/TODO'],
			['github_sponsors', 'http://github.com/fixtureuser'],
			['liberapay', 'https://liberapay.com/fixtureuser?tab=patrons'],
			['open_collective', 'https://opencollective.com/'],
			['ko_fi', 'https://ko-fi.com/fixtureuser']
		]) {
			expect(validateSupporterUrl(platform, url).ok, `${platform} ${url}`).toBe(false);
		}
	});

	it('revalidates external links and rejects unsafe or placeholder destinations', () => {
		expect(safeExternalUrl('https://github.com/fixtureuser/')).toBe(
			'https://github.com/fixtureuser'
		);
		expect(safeExternalUrl('https://liberapay.com/fixtureuser')).toBe(
			'https://liberapay.com/fixtureuser'
		);
		for (const candidate of [
			null,
			'',
			'javascript:alert(1)',
			'http://github.com/fixtureuser',
			'https://example.com/fixtureuser',
			'https://localhost/fixtureuser',
			'https://127.0.0.1/fixtureuser',
			'https://github.com/fixtureuser?ref=1',
			'https://github.com/fixtureuser#fragment',
			'https://user:pass@github.com/fixtureuser',
			'https://github.com:443/fixtureuser',
			'https://github.com/sponsors/username',
			'https://github.com/fixtureuser@example.org',
			`https://github.com/fixtureuser/${'a'.repeat(2050)}`
		]) {
			expect(safeExternalUrl(candidate), String(candidate)).toBeNull();
		}
		expect(openExternalUrl('https://github.com/fixtureuser')).toBe(false);
		expect(openExternalUrl('http://example.com/fixtureuser')).toBe(false);
	});
});

describe('public contributors and supporters', () => {
	it('filters private fields, invalid URLs and placeholders, then sorts deterministically', () => {
		const contributors = parseContributors({
			schema_version: 1,
			contributors: [
				{ name: 'Zed', role: 'Maintainer', url: 'https://github.com/zed' },
				{ name: 'Alice' },
				{ name: 'Alice' },
				{ name: 'Private Person', email: 'private@example.org' },
				{ name: 'private@example.org' },
				{ name: 'TBD' },
				{ name: 'Mallory', role: 'TODO' },
				{ name: 'Eve', url: 'http://github.com/eve' },
				{ name: 'Grace', url: 'https://example.com/grace' }
			]
		});
		expect(contributors.valid).toBe(true);
		expect(contributors.contributors).toEqual([
			{ name: 'Alice', role: null, url: null },
			{ name: 'Zed', role: 'Maintainer', url: 'https://github.com/zed' }
		]);

		const supporters = parseSupporters({
			schema_version: 1,
			updated_at: '2026-12-29T00:00:00Z',
			supporters: [
				{ platform: 'liberapay', name: 'Bob', url: 'https://liberapay.com/bob' },
				{ platform: 'github_sponsors', name: 'Alice', url: 'https://github.com/alice' },
				{ platform: 'github_sponsors', name: 'Alice', url: 'https://github.com/alice' },
				{ platform: 'ko_fi', name: 'Unsupported platform' },
				{ platform: 'github_sponsors', name: 'Private', private: true },
				{ platform: 'github_sponsors', name: 'Amount', amount: 10 },
				{ platform: 'github_sponsors', name: 'Email', email: 'private@example.org' },
				{ platform: 'liberapay', name: 'Eve', url: 'https://example.com/eve' },
				{ platform: 'open_collective', name: 'TBD' },
				{
					platform: 'open_collective',
					name: 'Carol',
					url: 'https://opencollective.com/carol'
				}
			]
		});
		expect(supporters.valid).toBe(true);
		expect(supporters.updatedAt).toBe('2026-12-29T00:00:00Z');
		expect(supporters.supporters).toEqual([
			{
				platform: 'github_sponsors',
				name: 'Alice',
				url: 'https://github.com/alice'
			},
			{ platform: 'liberapay', name: 'Bob', url: 'https://liberapay.com/bob' },
			{
				platform: 'open_collective',
				name: 'Carol',
				url: 'https://opencollective.com/carol'
			}
		]);
		for (const supporter of supporters.supporters) {
			expect(Object.keys(supporter).every((key) => ['platform', 'name', 'url'].includes(key))).toBe(
				true
			);
		}
	});

	it('rejects malformed contributor and supporter roots', () => {
		expect(parseContributors({ schema_version: 2, contributors: [] }).valid).toBe(false);
		expect(parseContributors({ schema_version: 1, contributors: [], extra: true }).valid).toBe(
			false
		);
		expect(parseSupporters({ schema_version: 1, supporters: [] }).valid).toBe(false);
		expect(
			parseSupporters({
				schema_version: 1,
				updated_at: '2026-12-29T00:00:00Z',
				supporters: [],
				extra: true
			}).valid
		).toBe(false);
	});
});

describe('support prompt presentation', () => {
	const baseState = {
		eligible: true,
		opt_out: false,
		snoozed_until_unix: null,
		next_eligible_unix: 1_700_000_000,
		blocked_reason: null,
		configured_channel_present: true
	};

	it('normalizes backend DTOs defensively', () => {
		expect(normalizeSupportPromptState(baseState)).toEqual(baseState);
		expect(
			normalizeSupportPromptState({
				...baseState,
				snoozed_until_unix: 12.9,
				blocked_reason: 'scheduled'
			})
		).toMatchObject({ snoozed_until_unix: 12, blocked_reason: 'scheduled' });
		expect(
			normalizeSupportPromptState({
				...baseState,
				snoozed_until_unix: undefined,
				next_eligible_unix: null,
				blocked_reason: null
			})
		).toMatchObject({ snoozed_until_unix: null, next_eligible_unix: null });
		for (const invalid of [
			null,
			[],
			{ ...baseState, eligible: 'yes' },
			{ ...baseState, opt_out: 1 },
			{ ...baseState, configured_channel_present: null },
			{ ...baseState, next_eligible_unix: -1 },
			{ ...baseState, snoozed_until_unix: Number.NaN },
			{ ...baseState, blocked_reason: 'unknown_reason' }
		]) {
			expect(normalizeSupportPromptState(invalid)).toBeNull();
		}
	});

	it('shows only eligible, configured, unblocked and locally unsuppressed reminders', () => {
		expect(canDisplaySupportPrompt(baseState)).toBe(true);
		expect(canDisplaySupportPrompt(baseState, { suppressed: true })).toBe(false);
		expect(canDisplaySupportPrompt(null)).toBe(false);
		expect(canDisplaySupportPrompt(undefined)).toBe(false);
		for (const patch of [
			{ eligible: false },
			{ opt_out: true },
			{ configured_channel_present: false },
			{ blocked_reason: 'scheduled' },
			{ blocked_reason: 'no_configured_channel' },
			{ blocked_reason: 'playback_active' },
			{ blocked_reason: 'party_running' }
		] as const) {
			expect(canDisplaySupportPrompt({ ...baseState, ...patch })).toBe(false);
		}
	});

	it('formats reminder dates safely', () => {
		expect(formatSupportDate(null)).toBeNull();
		expect(formatSupportDate(0)).toBeNull();
		expect(formatSupportDate(-5)).toBeNull();
		expect(formatSupportDate(Number.NaN)).toBeNull();
		expect(formatSupportDate(1_700_000_000)).toBeTruthy();
	});
});
