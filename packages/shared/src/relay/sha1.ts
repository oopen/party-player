/**
 * Pure TypeScript SHA-1 (RFC 3174) for environments where WebCrypto is unavailable,
 * such as guest pages served over LAN HTTP.
 *
 * SHA-1 is used here only for the relay's salted egress hashing scheme, not for
 * authentication or general-purpose cryptography.
 */

function encodeUtf8Fallback(input: string): Uint8Array {
	const bytes: number[] = [];
	for (let i = 0; i < input.length; i += 1) {
		let codePoint = input.charCodeAt(i);
		if (codePoint >= 0xd800 && codePoint <= 0xdbff) {
			const next = i + 1 < input.length ? input.charCodeAt(i + 1) : 0;
			if (next >= 0xdc00 && next <= 0xdfff) {
				codePoint = 0x10000 + ((codePoint - 0xd800) << 10) + (next - 0xdc00);
				i += 1;
			} else {
				codePoint = 0xfffd;
			}
		} else if (codePoint >= 0xdc00 && codePoint <= 0xdfff) {
			codePoint = 0xfffd;
		}

		if (codePoint < 0x80) {
			bytes.push(codePoint);
		} else if (codePoint < 0x800) {
			bytes.push(0xc0 | (codePoint >> 6), 0x80 | (codePoint & 0x3f));
		} else if (codePoint < 0x10000) {
			bytes.push(
				0xe0 | (codePoint >> 12),
				0x80 | ((codePoint >> 6) & 0x3f),
				0x80 | (codePoint & 0x3f)
			);
		} else {
			bytes.push(
				0xf0 | (codePoint >> 18),
				0x80 | ((codePoint >> 12) & 0x3f),
				0x80 | ((codePoint >> 6) & 0x3f),
				0x80 | (codePoint & 0x3f)
			);
		}
	}
	return Uint8Array.from(bytes);
}

function encodeUtf8(input: string): Uint8Array {
	if (typeof TextEncoder !== 'undefined') {
		return new TextEncoder().encode(input);
	}
	return encodeUtf8Fallback(input);
}

function rotl(value: number, bits: number): number {
	return ((value << bits) | (value >>> (32 - bits))) >>> 0;
}

/** Computes the raw 20-byte SHA-1 digest of a UTF-8 string or byte array. */
export function sha1Bytes(input: string | Uint8Array): Uint8Array {
	const message = typeof input === 'string' ? encodeUtf8(input) : input;
	const messageLength = message.length;
	const paddedLength = Math.ceil((messageLength + 9) / 64) * 64;
	const padded = new Uint8Array(paddedLength);
	padded.set(message);
	padded[messageLength] = 0x80;

	// Write the original message length in bits as a big-endian 64-bit integer.
	const bitLengthHigh = Math.floor(messageLength / 0x20000000) >>> 0;
	const bitLengthLow = (messageLength << 3) >>> 0;
	const lengthOffset = paddedLength - 8;
	padded[lengthOffset] = (bitLengthHigh >>> 24) & 0xff;
	padded[lengthOffset + 1] = (bitLengthHigh >>> 16) & 0xff;
	padded[lengthOffset + 2] = (bitLengthHigh >>> 8) & 0xff;
	padded[lengthOffset + 3] = bitLengthHigh & 0xff;
	padded[lengthOffset + 4] = (bitLengthLow >>> 24) & 0xff;
	padded[lengthOffset + 5] = (bitLengthLow >>> 16) & 0xff;
	padded[lengthOffset + 6] = (bitLengthLow >>> 8) & 0xff;
	padded[lengthOffset + 7] = bitLengthLow & 0xff;

	let h0 = 0x67452301;
	let h1 = 0xefcdab89;
	let h2 = 0x98badcfe;
	let h3 = 0x10325476;
	let h4 = 0xc3d2e1f0;

	const words = new Uint32Array(80);
	const view = new DataView(padded.buffer, padded.byteOffset, padded.byteLength);
	for (let blockOffset = 0; blockOffset < paddedLength; blockOffset += 64) {
		for (let i = 0; i < 16; i += 1) {
			words[i] = view.getUint32(blockOffset + i * 4, false);
		}
		for (let i = 16; i < 80; i += 1) {
			words[i] = rotl(words[i - 3] ^ words[i - 8] ^ words[i - 14] ^ words[i - 16], 1);
		}

		let a = h0;
		let b = h1;
		let c = h2;
		let d = h3;
		let e = h4;
		for (let i = 0; i < 80; i += 1) {
			let f: number;
			let k: number;
			if (i < 20) {
				f = (b & c) | (~b & d);
				k = 0x5a827999;
			} else if (i < 40) {
				f = b ^ c ^ d;
				k = 0x6ed9eba1;
			} else if (i < 60) {
				f = (b & c) | (b & d) | (c & d);
				k = 0x8f1bbcdc;
			} else {
				f = b ^ c ^ d;
				k = 0xca62c1d6;
			}
			const temp = (rotl(a, 5) + f + e + k + words[i]) >>> 0;
			e = d;
			d = c;
			c = rotl(b, 30);
			b = a;
			a = temp;
		}

		h0 = (h0 + a) >>> 0;
		h1 = (h1 + b) >>> 0;
		h2 = (h2 + c) >>> 0;
		h3 = (h3 + d) >>> 0;
		h4 = (h4 + e) >>> 0;
	}

	const digest = new Uint8Array(20);
	const state = [h0, h1, h2, h3, h4];
	for (let i = 0; i < state.length; i += 1) {
		const value = state[i] ?? 0;
		digest[i * 4] = (value >>> 24) & 0xff;
		digest[i * 4 + 1] = (value >>> 16) & 0xff;
		digest[i * 4 + 2] = (value >>> 8) & 0xff;
		digest[i * 4 + 3] = value & 0xff;
	}
	return digest;
}

/** Returns the lowercase hexadecimal SHA-1 digest of a UTF-8 string or byte array. */
export function sha1Hex(input: string | Uint8Array): string {
	const digest = sha1Bytes(input);
	let hex = '';
	for (let i = 0; i < digest.length; i += 1) {
		hex += (digest[i] ?? 0).toString(16).padStart(2, '0');
	}
	return hex;
}
