import { describe, expect, it } from 'vitest';
import {
	CHUNK_SIZE_BYTES,
	DEFAULT_MIN_THROUGHPUT_KBPS,
	DEFAULT_PROVIDER_CAPABILITIES,
	DETECTION_PROVIDERS,
	MAX_RELAY_FILE_BYTES,
	RELAY_DETECTION_HOSTS,
	acceptConsent,
	applyLaneObservation,
	canonicalizeIp,
	declineConsent,
	defaultProviderCapabilities,
	defaultProviderCapability,
	detectEgress,
	detectEgressFamily,
	formatThroughput,
	hostEgressHash,
	isAllowedRelayJobUrl,
	isRelayJobExpired,
	laneActiveEligible,
	laneBaseEligible,
	laneHashDiffers,
	lanePromptEligible,
	parseDetectedIp,
	parseRelayJobResponse,
	parseRelayUploadAck,
	pauseLane,
	relayChunkCount,
	relayChunkHeaders,
	relayChunkMeta,
	relayChunkRange,
	relayFetchChunk,
	resumeLane,
	revokeConsent,
	saltedEgressHash,
	saltedIpv6PrefixHash,
	sha1Bytes,
	sha1Hex,
	validateUploadChunkMeta,
	type DetectionFetch,
	type DetectionHttpResponse,
	type LaneState,
	type ProviderCapability,
	type RelayJob,
	type RelayUploadChunkMeta
} from '../src/relay';

const SALT = '00112233445566778899aabbccddeeff';

describe('pure SHA-1', () => {
	it('matches standard test vectors', () => {
		expect(sha1Hex('')).toBe('da39a3ee5e6b4b0d3255bfef95601890afd80709');
		expect(sha1Hex('abc')).toBe('a9993e364706816aba3e25717850c26c9cd0d89d');
		expect(sha1Hex('abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq')).toBe(
			'84983e441c3bd26ebaae4aa1f95129e5e54670f1'
		);
		expect(sha1Hex('The quick brown fox jumps over the lazy dog')).toBe(
			'2fd4e1c67a2d28fced849ee1bb76e7391b93eb12'
		);
	});

	it('hashes UTF-8 strings identically to their encoded bytes', () => {
		expect(sha1Hex('é')).toBe(sha1Hex(Uint8Array.from([0xc3, 0xa9])));
		expect(sha1Hex('🎵')).toBe(sha1Hex(Uint8Array.from([0xf0, 0x9f, 0x8e, 0xb5])));
		const digest = sha1Bytes('abc');
		expect(digest).toHaveLength(20);
		expect(
			Array.from(digest)
				.map((byte) => byte.toString(16).padStart(2, '0'))
				.join('')
		).toBe('a9993e364706816aba3e25717850c26c9cd0d89d');
	});
});

describe('relay canonicalization and salted hashes', () => {
	it('canonicalizes IPv4 and rejects malformed or mismatched addresses', () => {
		expect(canonicalizeIp('192.0.2.10', 'ipv4')).toBe('192.0.2.10');
		expect(canonicalizeIp(' 192.0.2.10\n', 'ipv4')).toBe('192.0.2.10');
		expect(canonicalizeIp('0.0.0.0', 'ipv4')).toBe('0.0.0.0');
		expect(canonicalizeIp('255.255.255.255', 'ipv4')).toBe('255.255.255.255');

		expect(canonicalizeIp('192.00.2.10', 'ipv4')).toBeNull();
		expect(canonicalizeIp('256.0.0.1', 'ipv4')).toBeNull();
		expect(canonicalizeIp('192.0.2', 'ipv4')).toBeNull();
		expect(canonicalizeIp('192.0.2.10.1', 'ipv4')).toBeNull();
		expect(canonicalizeIp('192.0.2.10 extra', 'ipv4')).toBeNull();
		expect(canonicalizeIp('2001:db8::1', 'ipv4')).toBeNull();
		expect(canonicalizeIp('192.0.2.10', 'ipv6')).toBeNull();
	});

	it('canonicalizes IPv6 with RFC5952 compression and longest-run rules', () => {
		expect(canonicalizeIp('2001:0db8:0000:0000:0000:0000:0000:0001', 'ipv6')).toBe('2001:db8::1');
		expect(canonicalizeIp('2001:db8:1:2:3:4:5:6', 'ipv6')).toBe('2001:db8:1:2:3:4:5:6');
		expect(canonicalizeIp('2001:db8:0:0:1:0:0:1', 'ipv6')).toBe('2001:db8::1:0:0:1');
		expect(canonicalizeIp('2001:db8:0:1:1:1:1:1', 'ipv6')).toBe('2001:db8:0:1:1:1:1:1');
		expect(canonicalizeIp('::', 'ipv6')).toBe('::');
		expect(canonicalizeIp('0:0:0:0:0:0:0:0', 'ipv6')).toBe('::');
		expect(canonicalizeIp('0000:0000:0000:0000:0000:0000:0000:0001', 'ipv6')).toBe('::1');
		expect(canonicalizeIp('fe80::1', 'ipv6')).toBe('fe80::1');
		expect(canonicalizeIp('::ffff:192.0.2.128', 'ipv6')).toBe('::ffff:c000:280');

		expect(canonicalizeIp('2001:db8::1::2', 'ipv6')).toBeNull();
		expect(canonicalizeIp('2001:db8:::1', 'ipv6')).toBeNull();
		expect(canonicalizeIp('fe80::1%eth0', 'ipv6')).toBeNull();
		expect(canonicalizeIp('[2001:db8::1]', 'ipv6')).toBeNull();
		expect(canonicalizeIp('2001:db8:1:2:3:4:5:6:7', 'ipv6')).toBeNull();
		expect(canonicalizeIp('2001:db8:1:2:3:4:5:zzzz', 'ipv6')).toBeNull();
		expect(canonicalizeIp('2001:db8:1:2:3:4:5:00001', 'ipv6')).toBeNull();
	});

	it('matches the shared salted egress hash and IPv6 /64 prefix vectors', () => {
		expect(saltedEgressHash(SALT, 'ipv4', '192.0.2.10')).toBe(
			'f50d90f0d9891f93d87cf7c55fa4a2607b2e5f10'
		);
		expect(saltedEgressHash(SALT, 'ipv6', '2001:db8::1')).toBe(
			'2aa5135bf5dcf4b66097bf9ec3939a21f3fa513a'
		);
		expect(hostEgressHash(SALT, 'ipv6', '2001:0db8:0000:0000:0000:0000:0000:0001')).toBe(
			'2aa5135bf5dcf4b66097bf9ec3939a21f3fa513a'
		);
		expect(hostEgressHash(SALT, 'ipv4', '2001:db8::1')).toBeNull();
		expect(hostEgressHash(SALT, 'ipv4', 'not-an-ip')).toBeNull();

		expect(saltedIpv6PrefixHash(SALT, '2001:db8::1')).toBe(
			'2ef06ae6288139f3900261bf7ee3a9b49a41654a'
		);
		expect(saltedIpv6PrefixHash(SALT, '2001:db8::abcd')).toBe(
			'2ef06ae6288139f3900261bf7ee3a9b49a41654a'
		);
		expect(saltedIpv6PrefixHash(SALT, '192.0.2.10')).toBeNull();
	});
});

describe('egress detection', () => {
	const response = (
		body: string,
		init: { ok?: boolean; status?: number } = {}
	): DetectionHttpResponse => ({
		...init,
		text: async () => body
	});

	it('defines exact provider order and CSP hosts', () => {
		expect(DETECTION_PROVIDERS.ipv4.map((provider) => provider.url)).toEqual([
			'https://api.ipify.org?format=json',
			'https://ipv4.icanhazip.com',
			'https://ipv4.seeip.org/jsonip'
		]);
		expect(DETECTION_PROVIDERS.ipv6.map((provider) => provider.url)).toEqual([
			'https://api6.ipify.org?format=json',
			'https://ipv6.icanhazip.com',
			'https://ipv6.seeip.org/jsonip'
		]);
		expect(DETECTION_PROVIDERS.auto.url).toBe('https://api64.ipify.org?format=json');
		expect(RELAY_DETECTION_HOSTS).toEqual([
			'api.ipify.org',
			'api64.ipify.org',
			'api6.ipify.org',
			'ipv4.icanhazip.com',
			'ipv6.icanhazip.com',
			'ipv4.seeip.org',
			'ipv6.seeip.org'
		]);
	});

	it('parses JSON and plain-text responses and rejects invalid or mismatched values', () => {
		expect(parseDetectedIp('{"ip":"203.0.113.10"}', 'ipv4')).toBe('203.0.113.10');
		expect(parseDetectedIp(' 203.0.113.11 \n', 'ipv4')).toBe('203.0.113.11');
		expect(parseDetectedIp('{"ip":"2001:0db8::1"}', 'ipv6')).toBe('2001:db8::1');
		expect(parseDetectedIp('2001:db8::2\n', 'ipv6')).toBe('2001:db8::2');

		expect(parseDetectedIp('{"ip":"2001:db8::1"}', 'ipv4')).toBeNull();
		expect(parseDetectedIp('203.0.113.10', 'ipv6')).toBeNull();
		expect(parseDetectedIp('203.0.113.10 extra', 'ipv4')).toBeNull();
		expect(parseDetectedIp('<html>203.0.113.10</html>', 'ipv4')).toBeNull();
		expect(parseDetectedIp('{"ip":}', 'ipv4')).toBeNull();
		expect(parseDetectedIp('{"ip":123}', 'ipv4')).toBeNull();
		expect(parseDetectedIp('', 'ipv4')).toBeNull();
	});

	it('falls back sequentially after errors and uses omit/no-store fetch options', async () => {
		const calls: string[] = [];
		const inits: Array<{ credentials: string; cache: string; signal: AbortSignal }> = [];
		const fetchImpl: DetectionFetch = async (url, init) => {
			calls.push(url);
			inits.push(init);
			if (url === 'https://api.ipify.org?format=json') {
				throw new Error('outer failure mentioning 203.0.113.77');
			}
			if (url === 'https://ipv4.icanhazip.com') return response('203.0.113.5\n');
			throw new Error('unexpected provider');
		};

		const result = await detectEgressFamily('ipv4', fetchImpl);
		expect(result).toEqual({
			family: 'ipv4',
			detected: true,
			provider: 'icanhazip',
			rawIp: '203.0.113.5'
		});
		expect(calls).toEqual(['https://api.ipify.org?format=json', 'https://ipv4.icanhazip.com']);
		expect(inits[0]?.credentials).toBe('omit');
		expect(inits[0]?.cache).toBe('no-store');
		expect(inits[0]?.signal).toBeInstanceOf(AbortSignal);
	});

	it('rejects mismatched families and invalid bodies before trying the next provider', async () => {
		const calls: string[] = [];
		const fetchImpl: DetectionFetch = async (url) => {
			calls.push(url);
			if (url === 'https://api.ipify.org?format=json') {
				return response('{"ip":"2001:db8::1"}');
			}
			if (url === 'https://ipv4.icanhazip.com') return response('<html>nope</html>');
			if (url === 'https://ipv4.seeip.org/jsonip') {
				return response('{"ip":"192.0.2.44"}');
			}
			throw new Error('unexpected provider');
		};

		const result = await detectEgressFamily('ipv4', fetchImpl);
		expect(result).toEqual({
			family: 'ipv4',
			detected: true,
			provider: 'seeip',
			rawIp: '192.0.2.44'
		});
		expect(calls).toEqual([
			'https://api.ipify.org?format=json',
			'https://ipv4.icanhazip.com',
			'https://ipv4.seeip.org/jsonip'
		]);
	});

	it('returns a sanitized failure without leaking raw IPs', async () => {
		const rawIp = '198.51.100.77';
		const fetchImpl: DetectionFetch = async () => {
			throw new Error(`provider failure for ${rawIp}`);
		};
		const result = await detectEgressFamily('ipv4', fetchImpl);
		expect(result.detected).toBe(false);
		if (!result.detected) {
			expect(result.error.length).toBeGreaterThan(0);
			expect(result.error).not.toContain(rawIp);
			expect(result.error).not.toContain('198.51.100');
		}
	});

	it('aborts a timed-out provider and falls back to the next one', async () => {
		let aborted = false;
		const fetchImpl: DetectionFetch = (url, init) => {
			if (url === 'https://api.ipify.org?format=json') {
				init.signal.addEventListener('abort', () => {
					aborted = true;
				});
				return new Promise<DetectionHttpResponse>(() => {});
			}
			if (url === 'https://ipv4.icanhazip.com') return Promise.resolve(response('192.0.2.9'));
			return Promise.reject(new Error('unexpected provider'));
		};

		const result = await detectEgressFamily('ipv4', fetchImpl, 10);
		expect(result).toEqual({
			family: 'ipv4',
			detected: true,
			provider: 'icanhazip',
			rawIp: '192.0.2.9'
		});
		expect(aborted).toBe(true);
	});

	it('runs IPv4/IPv6 concurrently and uses api64 only when both fail', async () => {
		const calls: string[] = [];
		const bothSucceed: DetectionFetch = async (url) => {
			calls.push(url);
			if (url === 'https://api.ipify.org?format=json') {
				return response('{"ip":"192.0.2.1"}');
			}
			if (url === 'https://api6.ipify.org?format=json') {
				return response('{"ip":"2001:db8::1"}');
			}
			throw new Error('unexpected provider');
		};
		const success = await detectEgress(bothSucceed);
		expect(success.ipv4).toEqual({
			family: 'ipv4',
			detected: true,
			provider: 'ipify',
			rawIp: '192.0.2.1'
		});
		expect(success.ipv6).toEqual({
			family: 'ipv6',
			detected: true,
			provider: 'ipify',
			rawIp: '2001:db8::1'
		});
		expect(calls).not.toContain('https://api64.ipify.org?format=json');

		const fallbackCalls: string[] = [];
		const autoFallback: DetectionFetch = async (url) => {
			fallbackCalls.push(url);
			if (url === 'https://api64.ipify.org?format=json') {
				return response('{"ip":"2001:db8::99"}');
			}
			throw new Error('family endpoint unavailable');
		};
		const fallback = await detectEgress(autoFallback);
		expect(fallback.ipv4.detected).toBe(false);
		expect(fallback.ipv6).toEqual({
			family: 'ipv6',
			detected: true,
			provider: 'ipify-auto',
			rawIp: '2001:db8::99'
		});
		const autoCalls = fallbackCalls.filter((url) => url === 'https://api64.ipify.org?format=json');
		expect(autoCalls).toHaveLength(1);
		expect(fallbackCalls).toHaveLength(7);
	});
});

function makeLane(overrides: Partial<LaneState> = {}): LaneState {
	return {
		family: 'ipv4',
		egressHash: 'client-hash',
		masterHash: 'master-hash',
		consent: 'none',
		throughputKbps: 600,
		rttMs: 35,
		probeOk: true,
		paused: false,
		hidden: false,
		metered: false,
		lowBattery: false,
		capabilities: defaultProviderCapabilities(),
		activeJobs: 0,
		bytesRelayed: 0,
		failures: 0,
		successRate: 1,
		ewmaThroughputKbps: 600,
		ewmaRttMs: 35,
		lastHeartbeatSecs: 100,
		...overrides
	};
}

describe('consent and eligibility', () => {
	it('enforces the 500 kbit/s threshold and different-hash requirement', () => {
		expect(DEFAULT_MIN_THROUGHPUT_KBPS).toBe(500);
		expect(laneBaseEligible(makeLane({ throughputKbps: 500 }))).toBe(true);
		expect(laneBaseEligible(makeLane({ throughputKbps: 499.99 }))).toBe(false);
		expect(laneBaseEligible(makeLane({ throughputKbps: 500 }), 500)).toBe(true);
		expect(laneBaseEligible(makeLane({ throughputKbps: 500 }), 501)).toBe(false);

		const sameHash = makeLane({ egressHash: 'master-hash', masterHash: 'master-hash' });
		expect(laneHashDiffers(sameHash)).toBe(false);
		expect(laneBaseEligible(sameHash)).toBe(false);
		expect(laneBaseEligible(makeLane({ egressHash: null }))).toBe(false);
		expect(laneBaseEligible(makeLane({ masterHash: null }))).toBe(false);
		expect(laneBaseEligible(makeLane({ probeOk: false }))).toBe(false);
	});

	it('gates prompts on consent none and active use on accepted consent', () => {
		const lane = makeLane();
		expect(lanePromptEligible(lane)).toBe(true);
		expect(laneActiveEligible(lane)).toBe(false);

		expect(lanePromptEligible(makeLane({ consent: 'prompted' }))).toBe(false);
		expect(lanePromptEligible(makeLane({ consent: 'declined' }))).toBe(false);
		expect(lanePromptEligible(makeLane({ consent: 'accepted' }))).toBe(false);
		expect(lanePromptEligible(makeLane({ consent: 'revoked' }))).toBe(false);
		expect(laneActiveEligible(makeLane({ consent: 'accepted' }))).toBe(true);
		expect(laneActiveEligible(makeLane({ consent: 'accepted', throughputKbps: 499.99 }))).toBe(
			false
		);
	});

	it('keeps consent across IP changes and toggles active eligibility dynamically', () => {
		const accepted = acceptConsent(makeLane(), 'ipv4');
		expect(accepted.consent).toBe('accepted');
		expect(laneActiveEligible(accepted)).toBe(true);

		const sameAsMaster = applyLaneObservation(accepted, {
			egressHash: 'master-hash',
			masterHash: 'master-hash'
		});
		expect(sameAsMaster.consent).toBe('accepted');
		expect(laneActiveEligible(sameAsMaster)).toBe(false);
		expect(lanePromptEligible(sameAsMaster)).toBe(false);

		const changed = applyLaneObservation(sameAsMaster, {
			egressHash: 'new-client-hash',
			masterHash: 'master-hash',
			probeOk: true,
			throughputKbps: 650
		});
		expect(changed.consent).toBe('accepted');
		expect(laneActiveEligible(changed)).toBe(true);
		expect(lanePromptEligible(changed)).toBe(false);

		// Original input was not mutated.
		expect(accepted.egressHash).toBe('client-hash');
		expect(accepted.throughputKbps).toBe(600);
	});

	it('never re-prompts after decline or revocation and preserves none on change', () => {
		const declined = declineConsent(makeLane());
		const changedDeclined = applyLaneObservation(declined, {
			egressHash: 'other-egress-hash',
			masterHash: 'master-hash',
			throughputKbps: 900,
			probeOk: true
		});
		expect(changedDeclined.consent).toBe('declined');
		expect(lanePromptEligible(changedDeclined)).toBe(false);
		expect(laneActiveEligible(changedDeclined)).toBe(false);

		const revoked = revokeConsent(acceptConsent(makeLane({ activeJobs: 3 }), 'ipv4'));
		expect(revoked.consent).toBe('revoked');
		expect(revoked.activeJobs).toBe(0);
		expect(laneActiveEligible(revoked)).toBe(false);
		expect(lanePromptEligible(revoked)).toBe(false);
		expect(laneActiveEligible(resumeLane(revoked))).toBe(false);

		const noneChanged = applyLaneObservation(makeLane(), {
			egressHash: 'another-hash',
			masterHash: 'master-hash'
		});
		expect(noneChanged.consent).toBe('none');
		expect(lanePromptEligible(noneChanged)).toBe(true);
	});

	it('applies consent only to the requested family and handles pause/resume immediately', () => {
		const ipv4 = makeLane();
		expect(acceptConsent(ipv4, 'ipv6').consent).toBe('none');
		expect(ipv4.consent).toBe('none');

		const accepted = acceptConsent(makeLane({ activeJobs: 2 }), 'ipv4');
		expect(laneActiveEligible(accepted)).toBe(true);
		const paused = pauseLane(accepted);
		expect(paused.paused).toBe(true);
		expect(paused.activeJobs).toBe(0);
		expect(paused.consent).toBe('accepted');
		expect(laneActiveEligible(paused)).toBe(false);
		expect(laneBaseEligible(paused)).toBe(false);

		const resumed = resumeLane(paused);
		expect(resumed.paused).toBe(false);
		expect(laneActiveEligible(resumed)).toBe(true);
	});

	it('disables base eligibility for hidden, metered and low-battery lanes', () => {
		expect(laneBaseEligible(makeLane({ hidden: true }))).toBe(false);
		expect(laneBaseEligible(makeLane({ metered: true }))).toBe(false);
		expect(laneBaseEligible(makeLane({ lowBattery: true }))).toBe(false);
		expect(laneBaseEligible(makeLane({ paused: true }))).toBe(false);
	});

	it('shares provider capability definitions and updates capabilities immutably', () => {
		const caps = defaultProviderCapabilities();
		expect(caps.youtube.provider).toBe('youtube');
		expect(caps.soundcloud.provider).toBe('soundcloud');
		expect(caps.youtube.browserEligible).toBe(false);
		expect(DEFAULT_PROVIDER_CAPABILITIES.youtube.provider).toBe('youtube');
		expect(DEFAULT_PROVIDER_CAPABILITIES.soundcloud.provider).toBe('soundcloud');

		const otherCaps = defaultProviderCapabilities();
		expect(otherCaps).not.toBe(caps);
		expect(otherCaps.youtube).not.toBe(caps.youtube);

		const youtubeCapability: ProviderCapability = {
			...defaultProviderCapability('youtube'),
			browserEligible: true,
			corsReadable: true,
			rangeSupported: true,
			ipv4Reachable: true,
			probeOk: true,
			throughputKbps: 900,
			rttMs: 30
		};
		const lane = makeLane();
		const updated = applyLaneObservation(lane, { capabilities: { youtube: youtubeCapability } });
		expect(updated.capabilities.youtube).toEqual(youtubeCapability);
		expect(updated.capabilities.soundcloud).toEqual(lane.capabilities.soundcloud);
		expect(updated.capabilities).not.toBe(lane.capabilities);
		expect(updated.capabilities.youtube).not.toBe(youtubeCapability);
		expect(lane.capabilities.youtube.browserEligible).toBe(false);
	});

	it('formats throughput and updates observation metrics immutably', () => {
		expect(formatThroughput(500)).toBe('500 kbit/s');
		expect(formatThroughput(1500)).toBe('1.5 Mbit/s');
		expect(formatThroughput(null)).toBe('—');

		const lane = makeLane();
		const updated = applyLaneObservation(lane, {
			ewmaThroughputKbps: 720,
			ewmaRttMs: 22,
			bytesRelayed: 4096,
			failures: 1,
			successRate: 0.9,
			lastHeartbeatSecs: 105,
			metered: true
		});
		expect(updated).not.toBe(lane);
		expect(updated.ewmaThroughputKbps).toBe(720);
		expect(updated.ewmaRttMs).toBe(22);
		expect(updated.bytesRelayed).toBe(4096);
		expect(updated.failures).toBe(1);
		expect(updated.successRate).toBe(0.9);
		expect(updated.lastHeartbeatSecs).toBe(105);
		expect(updated.metered).toBe(true);
		expect(lane.bytesRelayed).toBe(0);
	});
});

describe('relay chunk helpers', () => {
	const job: RelayJob = {
		jobId: 'job-1',
		partyInstanceId: 'party-1',
		relayDeviceId: 'device-1',
		provider: 'youtube',
		url: 'https://media.example.test/audio',
		rangeStart: 0,
		rangeEndInclusive: 24,
		maxBytes: 25,
		expiresAtSecs: 1000,
		nonce: 'nonce-1',
		sequence: 0,
		createdAtSecs: 900,
		signature: 'signature-1'
	};

	it('defines chunk limits and computes chunk counts/ranges', () => {
		expect(CHUNK_SIZE_BYTES).toBe(256 * 1024);
		expect(MAX_RELAY_FILE_BYTES).toBe(512 * 1024 * 1024);
		expect(relayChunkCount(0)).toBe(0);
		expect(relayChunkCount(1)).toBe(1);
		expect(relayChunkCount(CHUNK_SIZE_BYTES)).toBe(1);
		expect(relayChunkCount(CHUNK_SIZE_BYTES + 1)).toBe(2);
		expect(relayChunkCount(25, 10)).toBe(3);

		expect(relayChunkRange(0, 25, 10)).toEqual({
			index: 0,
			offset: 0,
			endExclusive: 10,
			endInclusive: 9,
			length: 10
		});
		expect(relayChunkRange(2, 25, 10)).toEqual({
			index: 2,
			offset: 20,
			endExclusive: 25,
			endInclusive: 24,
			length: 5
		});
		expect(relayChunkRange(3, 25, 10)).toBeNull();
		expect(relayChunkRange(-1, 25, 10)).toBeNull();
		expect(relayChunkRange(0, 0, 10)).toBeNull();
	});

	it('checks job expiry inclusively at the expiry timestamp', () => {
		expect(isRelayJobExpired(job, 999)).toBe(false);
		expect(isRelayJobExpired(job, 1000)).toBe(true);
		expect(isRelayJobExpired(job, 1001)).toBe(true);
	});

	it('builds upload chunk metadata and headers', () => {
		const data = Uint8Array.from([1, 2, 3, 4]);
		const chunk = relayFetchChunk(job, 1, CHUNK_SIZE_BYTES, data);
		expect(chunk).toEqual({
			jobId: 'job-1',
			relayDeviceId: 'device-1',
			sequence: 1,
			offset: CHUNK_SIZE_BYTES,
			data
		});
		expect(chunk.data).toBe(data);
		expect(relayChunkMeta(job, 0, 0)).toEqual({
			jobId: 'job-1',
			relayDeviceId: 'device-1',
			sequence: 0,
			offset: 0
		});
		const token = 'a'.repeat(64);
		expect(relayChunkHeaders(chunk, token, 25)).toEqual({
			'x-relay-job-id': 'job-1',
			'x-relay-device-id': 'device-1',
			'x-relay-token': token,
			'x-relay-sequence': '1',
			'x-relay-offset': String(CHUNK_SIZE_BYTES),
			'x-relay-total-size': '25'
		});
		expect(relayChunkHeaders(chunk, token)).not.toHaveProperty('x-relay-total-size');
	});

	it('validates upload chunk metadata against sequence, offset and job bounds', () => {
		const validMeta: RelayUploadChunkMeta = {
			jobId: 'job-1',
			relayDeviceId: 'device-1',
			sequence: 0,
			offset: 0,
			byteLength: 10
		};
		function validate(meta: RelayUploadChunkMeta): boolean {
			return validateUploadChunkMeta(meta, job, 25, 10);
		}

		expect(validate(validMeta)).toBe(true);
		expect(validate({ ...validMeta, sequence: 2, offset: 20, byteLength: 5 })).toBe(true);

		expect(validate({ ...validMeta, jobId: 'wrong-job' })).toBe(false);
		expect(validate({ ...validMeta, relayDeviceId: 'wrong-device' })).toBe(false);
		expect(validate({ ...validMeta, sequence: 1, offset: 0 })).toBe(false);
		expect(validate({ ...validMeta, byteLength: 11 })).toBe(false);
		expect(validate({ ...validMeta, byteLength: 5 })).toBe(false);
		expect(validate({ ...validMeta, sequence: 2, offset: 20 })).toBe(false);
	});
});

describe('relay job delivery and upload acknowledgements', () => {
	const signature = 'a'.repeat(64);
	const wireJob = {
		job: {
			job_id: 'job-1',
			party_instance_id: 'party-1',
			relay_device_id: 'device-1',
			provider: 'soundcloud',
			url: 'https://cf-hls-media.sndcdn.com/track.mp3',
			range_start: 0,
			range_end_inclusive: 24,
			max_bytes: 25,
			expires_at_secs: 1000,
			nonce: 'nonce-1',
			sequence: 0,
			created_at_secs: 900
		},
		signature
	};

	it('parses signed job responses into camelCase jobs', () => {
		expect(parseRelayJobResponse(wireJob)).toEqual({
			jobId: 'job-1',
			partyInstanceId: 'party-1',
			relayDeviceId: 'device-1',
			provider: 'soundcloud',
			url: 'https://cf-hls-media.sndcdn.com/track.mp3',
			rangeStart: 0,
			rangeEndInclusive: 24,
			maxBytes: 25,
			expiresAtSecs: 1000,
			nonce: 'nonce-1',
			sequence: 0,
			createdAtSecs: 900,
			signature
		});
		expect(parseRelayJobResponse({ job: null })).toBeNull();
		expect(parseRelayJobResponse({ ...wireJob, signature: 'not-a-signature' })).toBeNull();
		expect(
			parseRelayJobResponse({
				...wireJob,
				job: { ...wireJob.job, range_end_inclusive: null }
			})
		).toMatchObject({ rangeEndInclusive: null });
		expect(
			parseRelayJobResponse({
				...wireJob,
				job: { ...wireJob.job, provider: 'youtube' }
			})
		).toBeNull();
	});

	it('accepts only HTTPS reviewed provider media hostnames', () => {
		expect(isAllowedRelayJobUrl('https://rr1.googlevideo.com/videoplayback?id=1', 'youtube')).toBe(
			true
		);
		expect(isAllowedRelayJobUrl('https://cf-hls-media.sndcdn.com/a.mp3', 'soundcloud')).toBe(true);
		expect(isAllowedRelayJobUrl('http://rr1.googlevideo.com/a', 'youtube')).toBe(false);
		expect(isAllowedRelayJobUrl('https://user:pw@rr1.googlevideo.com/a', 'youtube')).toBe(false);
		expect(isAllowedRelayJobUrl('https://1.2.3.4/a', 'youtube')).toBe(false);
		expect(isAllowedRelayJobUrl('https://evil.example/a', 'youtube')).toBe(false);
		expect(isAllowedRelayJobUrl('https://googlevideo.com.evil.test/a', 'youtube')).toBe(false);
		expect(isAllowedRelayJobUrl('https://cf-hls-media.sndcdn.com/a.mp3', 'youtube')).toBe(false);
	});

	it('validates unbounded jobs against maxBytes and parses upload acks', () => {
		const unbounded = { ...jobForTest(), rangeEndInclusive: null };
		const meta = {
			jobId: 'job-1',
			relayDeviceId: 'device-1',
			sequence: 0,
			offset: 0,
			byteLength: 10
		};
		expect(validateUploadChunkMeta(meta, unbounded, 25, 10)).toBe(true);
		expect(validateUploadChunkMeta({ ...meta, byteLength: 11 }, unbounded, 25, 10)).toBe(false);
		expect(
			parseRelayUploadAck({
				job_id: 'job-1',
				sequence: 0,
				received_bytes: 10,
				complete: false
			})
		).toEqual({ jobId: 'job-1', sequence: 0, receivedBytes: 10, complete: false });
		expect(parseRelayUploadAck({ job_id: 'job-1', complete: true })).toBeNull();
	});
});

function jobForTest(): RelayJob {
	return {
		jobId: 'job-1',
		partyInstanceId: 'party-1',
		relayDeviceId: 'device-1',
		provider: 'youtube',
		url: 'https://rr1.googlevideo.com/a',
		rangeStart: 0,
		rangeEndInclusive: 24,
		maxBytes: 25,
		expiresAtSecs: 1000,
		nonce: 'nonce-1',
		sequence: 0,
		createdAtSecs: 900,
		signature: 'signature-1'
	};
}
