import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import {
	collectFundingErrors,
	normalizeSupporters,
	parseFundingYaml,
	scanTextForSecrets,
	validateChannelUrl,
	validateConfigData,
	validateContributorsData,
	validateFundingParity,
	validateSupportersData,
	validateSupporterUrl
} from './funding-lib.mjs';
import {
	buildUpdatedSnapshot,
	fetchGitHubSponsors,
	fetchLiberapaySupporters,
	fetchOpenCollectiveSupporters,
	redactSecrets,
	runUpdate
} from './update-supporters.mjs';

function baseConfig(overrides = {}) {
	const channels = [
		{ id: 'github_sponsors', enabled: false, username: null, url: null },
		{ id: 'ko_fi', enabled: false, username: null, url: null },
		{ id: 'liberapay', enabled: false, username: null, url: null },
		{ id: 'open_collective', enabled: false, username: null, url: null },
		{ id: 'buy_me_a_coffee', enabled: false, username: null, url: null }
	];
	for (const [id, entry] of Object.entries(overrides)) {
		const index = channels.findIndex((channel) => channel.id === id);
		assert.notEqual(index, -1, `unknown fixture channel ${id}`);
		channels[index] = { id, enabled: true, ...entry };
	}
	return { schema_version: 1, updated_at: '2026-12-29T00:00:00Z', channels };
}

function jsonResponse(body, status = 200) {
	return new Response(JSON.stringify(body), {
		status,
		headers: { 'content-type': 'application/json' }
	});
}

function existingGithubSnapshot() {
	return {
		schema_version: 1,
		updated_at: '2026-12-01T00:00:00.000Z',
		supporters: [
			{ platform: 'github_sponsors', name: 'Alice', url: 'https://github.com/alice' }
		]
	};
}

test('channel and supporter URLs enforce HTTPS, provider hosts, paths and placeholders', () => {
	assert.equal(validateChannelUrl('github_sponsors', 'https://github.com/sponsors/fixtureuser').ok, true);
	assert.equal(validateChannelUrl('ko_fi', 'https://ko-fi.com/fixtureuser').ok, true);
	assert.equal(validateChannelUrl('liberapay', 'https://liberapay.com/fixtureuser').ok, true);
	assert.equal(validateChannelUrl('open_collective', 'https://opencollective.com/fixture-project').ok, true);
	assert.equal(validateChannelUrl('buy_me_a_coffee', 'https://buymeacoffee.com/fixtureuser').ok, true);

	for (const [channelId, url] of [
		['github_sponsors', 'http://github.com/sponsors/fixtureuser'],
		['github_sponsors', 'https://github.com.evil.test/sponsors/fixtureuser'],
		['github_sponsors', 'https://github.com/sponsors/TBD'],
		['github_sponsors', 'https://github.com/sponsors/fixtureuser?ref=x'],
		['github_sponsors', 'https://github.com/sponsors/fixtureuser?'],
		['github_sponsors', 'https://github.com/sponsors/fixtureuser#'],
		['github_sponsors', 'https://user:pass@github.com/sponsors/fixtureuser'],
		['liberapay', 'https://example.com/fixtureuser'],
		['ko_fi', 'https://ko-fi.com/localhost'],
		['ko_fi', 'https://ko-fi.com/'],
		['unknown', 'https://github.com/sponsors/fixtureuser']
	]) {
		assert.equal(validateChannelUrl(channelId, url).ok, false, `${channelId} ${url}`);
	}

	assert.equal(validateSupporterUrl('github_sponsors', 'https://github.com/fixtureuser').ok, true);
	assert.equal(
		validateSupporterUrl('github_sponsors', 'https://github.com/sponsors/fixtureuser').ok,
		true
	);
	assert.equal(validateSupporterUrl('liberapay', 'https://liberapay.com/fixtureuser').ok, true);
	assert.equal(
		validateSupporterUrl('open_collective', 'https://opencollective.com/fixture-project').ok,
		true
	);
	assert.equal(validateSupporterUrl('github_sponsors', 'https://gitlab.com/fixtureuser').ok, false);
	assert.equal(validateSupporterUrl('github_sponsors', 'https://github.com/sponsors/TODO').ok, false);
});

test('config schema accepts pending and configured states and rejects invalid or private data', () => {
	const pending = validateConfigData(baseConfig());
	assert.deepEqual(pending.errors, []);
	assert.equal(pending.configuredChannels.size, 0);
	assert.equal(pending.declaredChannels, 5);

	const configured = validateConfigData(
		baseConfig({
			github_sponsors: {
				username: 'fixtureuser',
				url: 'https://github.com/sponsors/fixtureuser'
			},
			liberapay: { username: 'fixtureuser', url: 'https://liberapay.com/fixtureuser' }
		})
	);
	assert.deepEqual(configured.errors, []);
	assert.equal(configured.configuredChannels.size, 2);
	assert.equal(configured.configuredChannels.get('github_sponsors').username, 'fixtureuser');

	const disabledWithValues = baseConfig();
	disabledWithValues.channels[0].username = 'fixtureuser';
	disabledWithValues.channels[0].url = 'https://github.com/sponsors/fixtureuser';
	assert.ok(validateConfigData(disabledWithValues).errors.length > 0);

	for (const candidate of [
		{ ...baseConfig(), schema_version: 2 },
		{ ...baseConfig(), updated_at: 'not-a-date' },
		{ ...baseConfig(), channels: 'not-an-array' },
		{
			...baseConfig(),
			channels: [
				{
					id: 'github_sponsors',
					enabled: true,
					username: 'fixtureuser',
					url: 'https://github.com/sponsors/other'
				}
			]
		},
		{
			...baseConfig(),
			channels: [
				{
					id: 'github_sponsors',
					enabled: true,
					username: 'TBD',
					url: 'https://github.com/sponsors/TBD'
				}
			]
		},
		{
			...baseConfig(),
			channels: [
				{
					id: 'github_sponsors',
					enabled: true,
					username: 'fixtureuser',
					url: 'https://github.com/sponsors/fixtureuser',
					email: 'private@example.org'
				}
			]
		},
		{
			...baseConfig(),
			channels: [
				{ id: 'github_sponsors', enabled: false, username: null, url: null },
				{ id: 'github_sponsors', enabled: false, username: null, url: null }
			]
		}
	]) {
		assert.ok(validateConfigData(candidate).errors.length > 0);
	}
});

test('contributors and supporters validators enforce schema, privacy and URL constraints', () => {
	assert.deepEqual(validateContributorsData({ schema_version: 1, contributors: [] }).errors, []);
	assert.deepEqual(
		validateContributorsData({
			schema_version: 1,
			contributors: [
				{ name: 'Alice', role: 'Maintainer', url: 'https://github.com/alice' }
			]
		}).errors,
		[]
	);
	for (const bad of [
		{ schema_version: 1, contributors: [{ name: 'Alice', email: 'alice@example.org' }] },
		{ schema_version: 1, contributors: [{ name: 'TBD' }] },
		{ schema_version: 1, contributors: [{ name: 'Alice', url: 'http://github.com/alice' }] },
		{ schema_version: 1, contributors: [{ name: 'Alice', role: 'TODO' }] },
		{ schema_version: 2, contributors: [] }
	]) {
		assert.ok(validateContributorsData(bad).errors.length > 0);
	}

	const validSupporters = {
		schema_version: 1,
		updated_at: '2026-12-29T00:00:00.000Z',
		supporters: [
			{ platform: 'github_sponsors', name: 'Alice', url: 'https://github.com/alice' },
			{ platform: 'liberapay', name: 'Bob', url: 'https://liberapay.com/bob' }
		]
	};
	assert.deepEqual(validateSupportersData(validSupporters).errors, []);
	for (const bad of [
		{
			...validSupporters,
			supporters: [{ platform: 'github_sponsors', name: 'Alice', email: 'alice@example.org' }]
		},
		{ ...validSupporters, supporters: [{ platform: 'ko_fi', name: 'Alice' }] },
		{
			...validSupporters,
			supporters: [
				{
					platform: 'github_sponsors',
					name: 'Alice',
					url: 'https://github.com/sponsors/TODO'
				}
			]
		},
		{
			...validSupporters,
			supporters: [{ platform: 'github_sponsors', name: 'Alice', amount: 10 }]
		},
		{ ...validSupporters, updated_at: 'TBD' },
		{
			...validSupporters,
			supporters: [{ platform: 'github_sponsors', name: 'alice@example.org' }]
		}
	]) {
		assert.ok(validateSupportersData(bad).errors.length > 0);
	}
});

test('FUNDING.yml parser ignores commented placeholders and checks config parity', () => {
	const pendingConfig = validateConfigData(baseConfig());
	const commented = [
		'# github: TBD',
		'# ko_fi: your-kofi',
		'# liberapay: <username>',
		'# open_collective: example',
		'# buy_me_a_coffee: placeholder'
	].join('\n');
	assert.deepEqual(validateFundingParity(pendingConfig.configuredChannels, commented).errors, []);

	const configured = validateConfigData(
		baseConfig({
			github_sponsors: {
				username: 'fixtureuser',
				url: 'https://github.com/sponsors/fixtureuser'
			}
		})
	);
	assert.ok(
		validateFundingParity(configured.configuredChannels, commented).errors.length > 0,
		'configured app channel missing from FUNDING.yml'
	);
	assert.deepEqual(
		validateFundingParity(configured.configuredChannels, 'github: fixtureuser\n').errors,
		[]
	);
	assert.ok(
		validateFundingParity(configured.configuredChannels, 'github: otheruser\n').errors.length > 0
	);
	assert.ok(
		validateFundingParity(pendingConfig.configuredChannels, 'github: fixtureuser\n').errors
			.length > 0,
		'FUNDING.yml entry missing from app config'
	);
	assert.ok(
		validateFundingParity(pendingConfig.configuredChannels, 'github: TBD\n').errors.length > 0
	);
	assert.ok(
		validateFundingParity(
			pendingConfig.configuredChannels,
			'custom: https://github.com/fixtureuser\n'
		).errors.length > 0
	);

	const caseInsensitive = validateConfigData(
		baseConfig({
			github_sponsors: {
				username: 'FixtureUser',
				url: 'https://github.com/sponsors/FixtureUser'
			}
		})
	);
	assert.deepEqual(
		validateFundingParity(caseInsensitive.configuredChannels, 'github: fixtureuser\n').errors,
		[]
	);
	assert.ok(parseFundingYaml('github: [user-a, user-b]\n').errors.length > 0);
	assert.ok(parseFundingYaml('github: "unterminated\n').errors.length > 0);
});

test('secret scanner and redaction detect token-like content', () => {
	const errors = [];
	scanTextForSecrets(`token: ghp_${'a'.repeat(36)}`, 'fixture', errors);
	assert.equal(errors.length, 1);
	const redacted = redactSecrets(`value ghp_${'b'.repeat(36)}`, [`ghp_${'b'.repeat(36)}`]);
	assert.ok(redacted.includes('[redacted]'));
	assert.ok(!redacted.includes('ghp_'));
});

test('normalizeSupporters filters privacy, validates URLs, dedupes and sorts deterministically', () => {
	const normalized = normalizeSupporters([
		{ platform: 'liberapay', name: 'Bob', url: 'https://liberapay.com/bob' },
		{ platform: 'github_sponsors', name: 'Alice', url: 'https://github.com/alice' },
		{ platform: 'github_sponsors', name: ' alice ', url: 'https://github.com/sponsors/alice' },
		{ platform: 'github_sponsors', name: 'alice@example.org', url: 'https://github.com/bad' },
		{
			platform: 'github_sponsors',
			name: 'No Link',
			url: 'http://github.com/nolink',
			email: 'x@y.zz'
		}
	]);
	assert.deepEqual(normalized, [
		{ platform: 'github_sponsors', name: 'Alice', url: 'https://github.com/alice' },
		{ platform: 'github_sponsors', name: 'No Link' },
		{ platform: 'liberapay', name: 'Bob', url: 'https://liberapay.com/bob' }
	]);
});

test('GitHub Sponsors update maps public sponsors, filters private, paginates and hides token', async () => {
	const token = `ghp_${'A'.repeat(36)}`;
	const calls = [];
	const fetchImpl = async (url, init = {}) => {
		calls.push({ url: String(url), init });
		const payload = JSON.parse(init.body);
		assert.equal(String(url), 'https://api.github.com/graphql');
		assert.equal(init.headers.Authorization, `Bearer ${token}`);
		assert.match(payload.query, /includePrivate:\s*false/);
		assert.match(payload.query, /activeOnly:\s*true/);
		if (!payload.variables.cursor) {
			return jsonResponse({
				data: {
					user: {
						sponsorshipsAsMaintainer: {
							pageInfo: { hasNextPage: true, endCursor: 'cursor-1' },
							nodes: [
								{
									privacyLevel: 'PUBLIC',
									sponsorEntity: {
										__typename: 'User',
										login: 'alice',
										name: 'Alice',
										url: 'https://github.com/alice',
										email: 'alice@example.org',
										amount: 50
									}
								},
								{
									isActive: false,
									privacyLevel: 'PUBLIC',
									sponsorEntity: {
										__typename: 'User',
										login: 'past-sponsor',
										name: 'Past Sponsor'
									}
								},
								{
									privacyLevel: 'PRIVATE',
									sponsorEntity: {
										__typename: 'User',
										login: 'private-sponsor',
										name: 'Private Person'
									}
								},
								{
									isActive: true,
									privacyLevel: 'PUBLIC',
									sponsorEntity: {
										__typename: 'Organization',
										login: 'acme-org',
										name: 'Acme Org'
									}
								}
							]
						}
					}
				}
			});
		}
		assert.equal(payload.variables.cursor, 'cursor-1');
		return jsonResponse({
			data: {
				user: {
					sponsorshipsAsMaintainer: {
						pageInfo: { hasNextPage: false, endCursor: null },
						nodes: [
							{
								privacyLevel: 'PUBLIC',
								sponsorEntity: {
									__typename: 'User',
									login: 'bob',
									name: 'bob@example.org'
								}
							},
							{
								privacyLevel: 'PUBLIC',
								sponsorEntity: { __typename: 'User', login: 'alice', name: 'Alice' }
							}
						]
					}
				}
			}
		});
	};

	const result = await buildUpdatedSnapshot({
		config: baseConfig({
			github_sponsors: {
				username: 'fixtureorg',
				url: 'https://github.com/sponsors/fixtureorg'
			}
		}),
		existingSnapshot: null,
		token,
		fetchImpl,
		now: new Date('2026-12-30T12:00:00.000Z')
	});
	assert.equal(result.changed, true);
	assert.deepEqual(result.snapshot, {
		schema_version: 1,
		updated_at: '2026-12-30T12:00:00.000Z',
		supporters: [
			{ platform: 'github_sponsors', name: 'Acme Org', url: 'https://github.com/acme-org' },
			{ platform: 'github_sponsors', name: 'Alice', url: 'https://github.com/alice' },
			{ platform: 'github_sponsors', name: 'bob', url: 'https://github.com/bob' }
		]
	});
	const serialized = JSON.stringify(result);
	assert.ok(!serialized.includes(token));
	assert.ok(!serialized.includes('PRIVATE'));
	assert.ok(!serialized.includes('Past Sponsor'));
	assert.ok(!serialized.includes('alice@example.org'));
	assert.equal(calls.length, 2);
});

test('GitHub Sponsors missing token and malformed failures retain last-known-good data', async () => {
	const config = baseConfig({
		github_sponsors: {
			username: 'fixtureorg',
			url: 'https://github.com/sponsors/fixtureorg'
		}
	});
	const existing = existingGithubSnapshot();
	let called = false;
	const skipped = await buildUpdatedSnapshot({
		config,
		existingSnapshot: existing,
		token: '',
		fetchImpl: async () => {
			called = true;
			throw new Error('must not fetch without a token');
		},
		now: new Date('2026-12-30T12:00:00.000Z')
	});
	assert.equal(called, false);
	assert.equal(skipped.changed, false);
	assert.equal(skipped.snapshot, existing);
	assert.equal(skipped.snapshot.updated_at, '2026-12-01T00:00:00.000Z');
	assert.ok(skipped.warnings.some((warning) => warning.includes('FUNDING_SPONSORS_TOKEN not set')));

	const token = `ghp_${'B'.repeat(36)}`;
	const failures = [
		async () => {
			throw new Error(`network failure with token ${token}`);
		},
		async () => new Response(`{"bad": "${token}"`, { status: 200 }),
		async () => new Response('forbidden', { status: 403 }),
		async () =>
			jsonResponse({
				errors: [{ message: `GraphQL error ${token}` }],
				data: { user: null }
			})
	];
	for (const failure of failures) {
		const result = await buildUpdatedSnapshot({
			config,
			existingSnapshot: existing,
			token,
			fetchImpl: failure,
			now: new Date('2026-12-30T12:00:00.000Z')
		});
		assert.equal(result.changed, false);
		assert.deepEqual(result.snapshot.supporters, existing.supporters);
		const serialized = JSON.stringify(result);
		assert.ok(!serialized.includes(token), 'token must never leak into results or warnings');
		assert.ok(!serialized.includes('forbidden'), 'response bodies must not leak into warnings');
		assert.ok(result.warnings.length > 0);
	}
});

test('Liberapay fetch tolerates public JSON shapes and retains data on partial or malformed failures', async () => {
	const config = baseConfig({
		liberapay: { username: 'fixtureuser', url: 'https://liberapay.com/fixtureuser' }
	});
	const fetchImpl = async (url) => {
		const target = String(url);
		if (target === 'https://liberapay.com/fixtureuser/public.json') {
			return jsonResponse({ username: 'fixtureuser', display_name: 'Fixture User' });
		}
		if (target === 'https://liberapay.com/fixtureuser/patrons/public.json') {
			return jsonResponse({
				patrons: [
					{ username: 'bob', display_name: 'Bob B' },
					{
						username: 'alice',
						public_name: 'Alice A',
						email: 'alice@example.org',
						amount: 10
					},
					'carol'
				]
			});
		}
		throw new Error(`unexpected URL ${target}`);
	};
	const result = await buildUpdatedSnapshot({
		config,
		existingSnapshot: null,
		token: '',
		fetchImpl,
		now: new Date('2026-12-30T12:00:00.000Z')
	});
	assert.deepEqual(result.snapshot.supporters, [
		{ platform: 'liberapay', name: 'Alice A', url: 'https://liberapay.com/alice' },
		{ platform: 'liberapay', name: 'Bob B', url: 'https://liberapay.com/bob' },
		{ platform: 'liberapay', name: 'carol', url: 'https://liberapay.com/carol' }
	]);
	assert.deepEqual(validateSupportersData(result.snapshot).errors, []);

	const existing = {
		schema_version: 1,
		updated_at: '2026-12-01T00:00:00.000Z',
		supporters: [{ platform: 'liberapay', name: 'Old Patron', url: 'https://liberapay.com/old' }]
	};
	const failures = [
		async (url) => {
			if (String(url).endsWith('/patrons/public.json')) {
				return new Response('server error', { status: 500 });
			}
			return jsonResponse({ username: 'fixtureuser' });
		},
		async (url) => {
			if (String(url).endsWith('/patrons/public.json')) {
				return new Response('{not-json', { status: 200 });
			}
			return jsonResponse({ username: 'fixtureuser' });
		},
		async (url) => {
			if (String(url).endsWith('/patrons/public.json')) {
				return jsonResponse({ patrons: [] });
			}
			return jsonResponse({ username: 'someone-else' });
		},
		async (url) => {
			if (String(url).endsWith('/patrons/public.json')) {
				return jsonResponse({ unexpected: [] });
			}
			return jsonResponse({ username: 'fixtureuser' });
		}
	];
	for (const failure of failures) {
		const retained = await buildUpdatedSnapshot({
			config,
			existingSnapshot: existing,
			token: '',
			fetchImpl: failure,
			now: new Date('2026-12-30T12:00:00.000Z')
		});
		assert.equal(retained.changed, false);
		assert.deepEqual(retained.snapshot.supporters, existing.supporters);
		assert.ok(retained.warnings.length > 0);
	}
});

test('Open Collective is fetched only when configured and retains data on errors', async () => {
	const config = baseConfig({
		open_collective: {
			username: 'fixture-collective',
			url: 'https://opencollective.com/fixture-collective'
		}
	});
	const calls = [];
	const fetchImpl = async (url, init = {}) => {
		calls.push({ url: String(url), init });
		const payload = JSON.parse(init.body);
		assert.match(payload.query, /members\(role:\s*BACKER/);
		return jsonResponse({
			data: {
				account: {
					members: {
						totalCount: 3,
						nodes: [
							{ account: { name: 'Backer One', slug: 'backer-one' } },
							{
								account: {
									name: 'Hidden Backer',
									slug: 'hidden-backer',
									isIncognito: true
								}
							},
							{ account: { name: 'Backer Two', slug: 'backer-two' } }
						]
					}
				}
			}
		});
	};
	const result = await buildUpdatedSnapshot({
		config,
		existingSnapshot: null,
		token: '',
		fetchImpl,
		now: new Date('2026-12-30T12:00:00.000Z')
	});
	assert.equal(calls.length, 1);
	assert.ok(!JSON.stringify(result).includes('Hidden Backer'));
	assert.deepEqual(result.snapshot.supporters, [
		{
			platform: 'open_collective',
			name: 'Backer One',
			url: 'https://opencollective.com/backer-one'
		},
		{
			platform: 'open_collective',
			name: 'Backer Two',
			url: 'https://opencollective.com/backer-two'
		}
	]);

	const existing = {
		schema_version: 1,
		updated_at: '2026-12-01T00:00:00.000Z',
		supporters: [
			{
				platform: 'open_collective',
				name: 'Old Backer',
				url: 'https://opencollective.com/old-backer'
			}
		]
	};
	const retained = await buildUpdatedSnapshot({
		config,
		existingSnapshot: existing,
		token: '',
		fetchImpl: async () => jsonResponse({ errors: [{ message: 'boom' }] }),
		now: new Date('2026-12-30T12:00:00.000Z')
	});
	assert.equal(retained.changed, false);
	assert.deepEqual(retained.snapshot.supporters, existing.supporters);
	assert.ok(retained.warnings.length > 0);
});

test('fetch helpers reject missing tokens and invalid configuration values', async () => {
	const skipped = await fetchGitHubSponsors({ username: 'fixtureuser', token: '' });
	assert.equal(skipped.skipped, true);
	assert.equal(skipped.reason, 'missing_token');
	await assert.rejects(() =>
		fetchGitHubSponsors({
			username: 'TBD',
			token: 'token',
			fetchImpl: async () => {
				throw new Error('must not fetch');
			}
		})
	);
	await assert.rejects(() =>
		fetchLiberapaySupporters({
			username: 'fixtureuser',
			fetchImpl: async () => {
				throw new Error('must not fetch');
			},
			baseUrl: 'http://localhost'
		})
	);
	await assert.rejects(() =>
		fetchOpenCollectiveSupporters({
			slug: 'fixture-collective',
			fetchImpl: async () => {
				throw new Error('must not fetch');
			},
			endpoint: 'http://localhost/graphql'
		})
	);
});

test('runUpdate writes atomically only on meaningful content changes and preserves updated_at', async () => {
	const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'party-funding-'));
	try {
		const fundingDir = path.join(dir, 'apps/master/src/lib/funding');
		await fs.mkdir(fundingDir, { recursive: true });
		const config = baseConfig({
			liberapay: { username: 'fixtureuser', url: 'https://liberapay.com/fixtureuser' }
		});
		await fs.writeFile(path.join(fundingDir, 'config.json'), JSON.stringify(config), 'utf8');
		const supportersFile = path.join(fundingDir, 'supporters.json');
		await fs.writeFile(
			supportersFile,
			JSON.stringify({
				schema_version: 1,
				updated_at: '2026-01-01T00:00:00.000Z',
				supporters: []
			}),
			'utf8'
		);

		let patrons = [
			{ username: 'zoe', display_name: 'Zoe' },
			{ username: 'amy', display_name: 'Amy' },
			{ username: 'amy', display_name: 'Amy' }
		];
		const fetchImpl = async (url) => {
			if (String(url).endsWith('/patrons/public.json')) {
				return jsonResponse(patrons);
			}
			return jsonResponse({ username: 'fixtureuser' });
		};

		const dryRun = await runUpdate({
			root: dir,
			token: '',
			fetchImpl,
			now: new Date('2026-12-30T09:00:00.000Z'),
			dryRun: true
		});
		assert.equal(dryRun.changed, true);
		assert.equal(dryRun.written, false);
		const dryRunSnapshot = JSON.parse(await fs.readFile(supportersFile, 'utf8'));
		assert.deepEqual(dryRunSnapshot.supporters, [], 'dry run must not modify the snapshot');

		const first = await runUpdate({
			root: dir,
			token: '',
			fetchImpl,
			now: new Date('2026-12-30T10:00:00.000Z')
		});
		assert.equal(first.changed, true);
		assert.equal(first.written, true);
		assert.deepEqual(first.snapshot.supporters, [
			{ platform: 'liberapay', name: 'Amy', url: 'https://liberapay.com/amy' },
			{ platform: 'liberapay', name: 'Zoe', url: 'https://liberapay.com/zoe' }
		]);
		assert.equal(first.snapshot.updated_at, '2026-12-30T10:00:00.000Z');
		const written = await fs.readFile(supportersFile, 'utf8');
		assert.equal(written, `${JSON.stringify(first.snapshot, null, '\t')}\n`);

		const second = await runUpdate({
			root: dir,
			token: '',
			fetchImpl,
			now: new Date('2026-12-31T10:00:00.000Z')
		});
		assert.equal(second.changed, false);
		assert.equal(second.written, false);
		assert.equal(second.snapshot.updated_at, '2026-12-30T10:00:00.000Z');
		assert.equal(await fs.readFile(supportersFile, 'utf8'), written);

		patrons = [...patrons, { username: 'newpatron', display_name: 'New Patron' }];
		const check = await runUpdate({
			root: dir,
			token: '',
			fetchImpl,
			now: new Date('2027-01-01T00:00:00.000Z'),
			check: true
		});
		assert.equal(check.wouldChange, true);
		assert.equal(check.written, false);
		assert.equal(await fs.readFile(supportersFile, 'utf8'), written);

		const third = await runUpdate({
			root: dir,
			token: '',
			fetchImpl,
			now: new Date('2027-01-02T00:00:00.000Z')
		});
		assert.equal(third.changed, true);
		assert.equal(third.written, true);
		assert.equal(third.snapshot.updated_at, '2027-01-02T00:00:00.000Z');
		assert.equal(third.snapshot.supporters.length, 3);
		const entries = await fs.readdir(fundingDir);
		assert.deepEqual(entries.sort(), ['config.json', 'supporters.json']);
	} finally {
		await fs.rm(dir, { recursive: true, force: true });
	}
});

test('committed funding data passes repository validation', () => {
	const repoRoot = path.resolve(import.meta.dirname, '..');
	const { errors } = collectFundingErrors(repoRoot);
	assert.deepEqual(errors, []);
});
