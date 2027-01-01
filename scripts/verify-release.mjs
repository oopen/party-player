#!/usr/bin/env node
// Verify assembled release assets, manifests, updater signatures and SHA-256 checksums.
// Usage: node scripts/verify-release.mjs <suffix> [assets-dir]
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';

const [suffix, assetsArg = 'release-assets'] = process.argv.slice(2);
if (!suffix) {
	console.error('Usage: node scripts/verify-release.mjs <suffix> [assets-dir]');
	process.exit(2);
}
const assetsDir = path.resolve(assetsArg);
if (!fs.existsSync(assetsDir)) {
	console.error(`Assets directory does not exist: ${assetsDir}`);
	process.exit(1);
}

const required = [
	`party-player-master-linux-amd64-${suffix}`,
	`party-player-master-linux-amd64-${suffix}.AppImage`,
	`party-player-master-linux-amd64-${suffix}.AppImage.sig`,
	`party-player-master-linux-arm64-${suffix}`,
	`party-player-master-linux-arm64-${suffix}.AppImage`,
	`party-player-master-linux-arm64-${suffix}.AppImage.sig`,
	`party-player-master-windows-x64-${suffix}.exe`,
	`party-player-master-windows-x64-${suffix}-setup.exe`,
	`party-player-master-windows-x64-${suffix}-setup.exe.sig`,
	`party-player-master-windows-arm64-${suffix}.exe`,
	`party-player-master-windows-arm64-${suffix}-setup.exe`,
	`party-player-master-windows-arm64-${suffix}-setup.exe.sig`,
	`party-player-master-android-arm64-${suffix}.apk`,
	`party-player-master-android-armv7-${suffix}.apk`,
	`party-player-master-android-x86_64-${suffix}.apk`,
	`party-player-master-android-x86-${suffix}.apk`,
	`sbom-${suffix}.cdx.json`,
	`party-player-${suffix}-release.json`,
	'latest.json',
	`SHA256SUMS-${suffix}`,
];

const errors = [];
for (const name of required) {
	const full = path.join(assetsDir, name);
	if (!fs.existsSync(full)) errors.push(`missing required asset: ${name}`);
}

const checksumsPath = path.join(assetsDir, `SHA256SUMS-${suffix}`);
if (fs.existsSync(checksumsPath)) {
	const listed = new Set();
	for (const line of fs.readFileSync(checksumsPath, 'utf8').trim().split('\n')) {
		if (!line) continue;
		const match = /^([0-9a-f]{64})  (.+)$/.exec(line);
		if (!match) {
			errors.push(`invalid checksum line: ${line}`);
			continue;
		}
		const [, expectedHash, name] = match;
		listed.add(name);
		const full = path.join(assetsDir, name);
		if (!fs.existsSync(full)) {
			errors.push(`checksum lists missing file: ${name}`);
			continue;
		}
		const actualHash = crypto.createHash('sha256').update(fs.readFileSync(full)).digest('hex');
		if (actualHash !== expectedHash) errors.push(`checksum mismatch: ${name}`);
	}
	for (const entry of fs.readdirSync(assetsDir)) {
		if (entry === `SHA256SUMS-${suffix}`) continue;
		if (!listed.has(entry)) errors.push(`asset not covered by checksums: ${entry}`);
	}
}

const expectedVersion = suffix.replace(/^v/, '');

function signatureVersion(signature) {
	const decoded = Buffer.from(signature.trim(), 'base64').toString('utf8');
	const trusted = decoded
		.split(/\r?\n/)
		.find((line) => line.startsWith('trusted comment:'));
	const match = trusted ? /\bversion:([0-9]+\.[0-9]+\.[0-9]+)\b/.exec(trusted) : null;
	return match ? match[1] : null;
}

function checkSignatureVersion(label, signature) {
	const signedVersion = signatureVersion(signature);
	if (!signedVersion) {
		errors.push(`updater signature has no version metadata: ${label}`);
		return;
	}
	if (signedVersion !== expectedVersion) {
		errors.push(
			`updater signature version mismatch: ${label} signed for ${signedVersion}, expected ${expectedVersion}`
		);
	}
}

const latestPath = path.join(assetsDir, 'latest.json');
if (fs.existsSync(latestPath)) {
	try {
		const latest = JSON.parse(fs.readFileSync(latestPath, 'utf8'));
		if (latest.version !== expectedVersion) {
			errors.push(
				`latest.json version mismatch: ${latest.version ?? '<missing>'}, expected ${expectedVersion}`
			);
		}
		const expectedTargets = [
			'linux-x86_64',
			'linux-aarch64',
			'windows-x86_64',
			'windows-aarch64',
		];
		for (const target of expectedTargets) {
			const entry = latest.platforms?.[target];
			if (!entry) errors.push(`latest.json missing platform: ${target}`);
			else {
				if (!entry.signature) errors.push(`latest.json empty signature: ${target}`);
				else checkSignatureVersion(`latest.json ${target}`, entry.signature);
				if (!entry.url) errors.push(`latest.json missing url: ${target}`);
			}
		}
	} catch (error) {
		errors.push(`invalid latest.json: ${error.message ?? error}`);
	}
}

const sigFiles = required.filter((name) => name.endsWith('.sig'));
for (const sig of sigFiles) {
	const full = path.join(assetsDir, sig);
	if (!fs.existsSync(full)) continue;
	const signature = fs.readFileSync(full, 'utf8').trim();
	if (signature.length === 0) {
		errors.push(`empty signature file: ${sig}`);
		continue;
	}
	checkSignatureVersion(sig, signature);
}

const releaseManifestPath = path.join(assetsDir, `party-player-${suffix}-release.json`);
if (fs.existsSync(releaseManifestPath)) {
	try {
		const manifest = JSON.parse(fs.readFileSync(releaseManifestPath, 'utf8'));
		if (manifest.release_id !== suffix) {
			errors.push(`release manifest release_id mismatch: ${manifest.release_id}`);
		}
		if (!Array.isArray(manifest.builds) || manifest.builds.length !== 12) {
			errors.push(`release manifest expected 12 builds, got ${manifest.builds?.length}`);
		}
	} catch (error) {
		errors.push(`invalid release manifest: ${error.message ?? error}`);
	}
}

if (errors.length > 0) {
	for (const error of errors) console.error(error);
	console.error(`\nRelease verification failed with ${errors.length} error(s).`);
	process.exit(1);
}
console.log(`Release verification passed for ${suffix} (${required.length} required assets).`);
