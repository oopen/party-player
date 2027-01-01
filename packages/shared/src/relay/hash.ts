import { sha1Hex } from './sha1';

export type RelayFamily = 'ipv4' | 'ipv6';

const MAX_IP_INPUT_LENGTH = 64;
const WHITESPACE_OR_CONTROL = /[\s\u0000-\u001f\u007f-\u009f]/;
const IPV4_OCTET = /^(0|[1-9]\d{0,2})$/;
const IPV6_GROUP = /^[0-9a-fA-F]{1,4}$/;
const IPV6_ALLOWED = /^[0-9a-fA-F:.]+$/;

function parseIpv4Parts(value: string): number[] | null {
	const parts = value.split('.');
	if (parts.length !== 4) return null;
	const octets: number[] = [];
	for (const part of parts) {
		if (!IPV4_OCTET.test(part)) return null;
		const octet = Number(part);
		if (!Number.isInteger(octet) || octet < 0 || octet > 255) return null;
		octets.push(octet);
	}
	return octets;
}

function formatIpv4(octets: number[]): string {
	return octets.join('.');
}

function parseIpv6Groups(value: string): number[] | null {
	if (!value || !value.includes(':')) return null;
	if (!IPV6_ALLOWED.test(value)) return null;

	let normalized = value;
	// Support an embedded IPv4 dotted-quad in the last 32 bits.
	if (normalized.includes('.')) {
		const lastColon = normalized.lastIndexOf(':');
		if (lastColon < 0) return null;
		const ipv4Tail = normalized.slice(lastColon + 1);
		if (ipv4Tail.includes(':')) return null;
		const octets = parseIpv4Parts(ipv4Tail);
		if (!octets) return null;
		const high = ((octets[0] ?? 0) << 8) | (octets[1] ?? 0);
		const low = ((octets[2] ?? 0) << 8) | (octets[3] ?? 0);
		normalized = `${normalized.slice(0, lastColon + 1)}${high.toString(16)}:${low.toString(16)}`;
	}

	const doubleColonIndex = normalized.indexOf('::');
	if (doubleColonIndex >= 0) {
		if (normalized.indexOf('::', doubleColonIndex + 2) >= 0) return null;
		const leftText = normalized.slice(0, doubleColonIndex);
		const rightText = normalized.slice(doubleColonIndex + 2);
		const leftGroups = leftText === '' ? [] : leftText.split(':');
		const rightGroups = rightText === '' ? [] : rightText.split(':');
		if (leftGroups.some((group) => group === '') || rightGroups.some((group) => group === '')) {
			return null;
		}
		if (leftGroups.length + rightGroups.length >= 8) return null;
		const parsedLeft: number[] = [];
		for (const group of leftGroups) {
			if (!IPV6_GROUP.test(group)) return null;
			parsedLeft.push(parseInt(group, 16));
		}
		const parsedRight: number[] = [];
		for (const group of rightGroups) {
			if (!IPV6_GROUP.test(group)) return null;
			parsedRight.push(parseInt(group, 16));
		}
		const zeroCount = 8 - parsedLeft.length - parsedRight.length;
		return [...parsedLeft, ...new Array<number>(zeroCount).fill(0), ...parsedRight];
	}

	const groups = normalized.split(':');
	if (groups.length !== 8) return null;
	const parsed: number[] = [];
	for (const group of groups) {
		if (!IPV6_GROUP.test(group)) return null;
		parsed.push(parseInt(group, 16));
	}
	return parsed;
}

function formatIpv6(groups: number[]): string {
	if (groups.length !== 8) return '';
	let bestStart = -1;
	let bestLength = 0;
	let i = 0;
	while (i < 8) {
		if (groups[i] !== 0) {
			i += 1;
			continue;
		}
		let end = i;
		while (end < 8 && groups[end] === 0) end += 1;
		const length = end - i;
		if (length >= 2 && length > bestLength) {
			bestStart = i;
			bestLength = length;
		}
		i = end;
	}
	const hexGroups = groups.map((group) => (group ?? 0).toString(16));
	if (bestStart < 0) return hexGroups.join(':');
	const left = hexGroups.slice(0, bestStart).join(':');
	const right = hexGroups.slice(bestStart + bestLength).join(':');
	return `${left}::${right}`;
}

/**
 * Canonicalizes an IPv4 or IPv6 address into the textual form used by the relay
 * hashing protocol. Returns null for invalid values or a family mismatch.
 */
export function canonicalizeIp(raw: string, expected: RelayFamily): string | null {
	if (typeof raw !== 'string') return null;
	const trimmed = raw.trim();
	if (!trimmed || trimmed.length > MAX_IP_INPUT_LENGTH) return null;
	if (WHITESPACE_OR_CONTROL.test(trimmed)) return null;

	if (expected === 'ipv4') {
		const octets = parseIpv4Parts(trimmed);
		return octets ? formatIpv4(octets) : null;
	}
	if (expected === 'ipv6') {
		const groups = parseIpv6Groups(trimmed);
		return groups ? formatIpv6(groups) : null;
	}
	return null;
}

/** Computes the lowercase salted SHA-1 egress hash for a canonical IP value. */
export function saltedEgressHash(
	saltHex: string,
	family: RelayFamily,
	canonicalIp: string
): string {
	return sha1Hex(`${saltHex}:${family}:${canonicalIp}`);
}

/** Canonicalizes a raw IP value and computes its salted egress hash. */
export function hostEgressHash(saltHex: string, family: RelayFamily, rawIp: string): string | null {
	const canonical = canonicalizeIp(rawIp, family);
	if (canonical === null) return null;
	return saltedEgressHash(saltHex, family, canonical);
}

/**
 * Computes the salted hash of the canonical IPv6 /64 prefix (last 64 bits zeroed).
 */
export function saltedIpv6PrefixHash(saltHex: string, canonicalIp: string): string | null {
	const canonical = canonicalizeIp(canonicalIp, 'ipv6');
	if (canonical === null) return null;
	const groups = parseIpv6Groups(canonical);
	if (!groups) return null;
	for (let i = 4; i < 8; i += 1) groups[i] = 0;
	const prefix = formatIpv6(groups);
	return sha1Hex(`${saltHex}:ipv6:${prefix}/64`);
}
