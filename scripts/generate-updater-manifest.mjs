#!/usr/bin/env node
// Build the signed Tauri updater static manifest (latest.json) from the release manifest
// and the updater `.sig` files produced by `tauri build --createUpdaterArtifacts`.
//
// Usage:
//   node scripts/generate-updater-manifest.mjs <assets-dir> <release-id> <release-url> <download-base-url>
import fs from 'node:fs';
import path from 'node:path';

const [assetsArg, releaseId, releaseUrl, downloadBaseUrl] = process.argv.slice(2);
if (!assetsArg || !releaseId || !releaseUrl || !downloadBaseUrl) {
	console.error(
		'Usage: generate-updater-manifest.mjs <assets-dir> <release-id> <release-url> <download-base-url>',
	);
	process.exit(1);
}
if (!/^[A-Za-z0-9._-]+$/.test(releaseId)) {
	console.error(`Invalid release id: ${releaseId}`);
	process.exit(1);
}

const assetsDir = path.resolve(assetsArg);
const releaseManifestPath = path.join(assetsDir, `party-player-${releaseId}-release.json`);
if (!fs.existsSync(releaseManifestPath)) {
	console.error(`Missing release manifest: ${releaseManifestPath}`);
	process.exit(1);
}
const releaseManifest = JSON.parse(fs.readFileSync(releaseManifestPath, 'utf8'));
const version = String(releaseManifest.version ?? releaseId.replace(/^v/, ''));
const builds = Array.isArray(releaseManifest.builds) ? releaseManifest.builds : [];

const PLATFORM_TARGETS = [
	{ platform: 'linux', arch: 'amd64', kind: 'appimage', target: 'linux-x86_64' },
	{ platform: 'linux', arch: 'arm64', kind: 'appimage', target: 'linux-aarch64' },
	{ platform: 'windows', arch: 'x64', kind: 'nsis', target: 'windows-x86_64' },
	{ platform: 'windows', arch: 'arm64', kind: 'nsis', target: 'windows-aarch64' },
];

const platforms = {};
for (const target of PLATFORM_TARGETS) {
	const build = builds.find(
		(candidate) =>
			candidate.platform === target.platform &&
			candidate.arch === target.arch &&
			candidate.kind === target.kind,
	);
	if (!build) {
		console.error(
			`Missing updater build for ${target.target} (${target.platform}/${target.arch}/${target.kind})`,
		);
		process.exit(1);
	}
	const sigPath = path.join(assetsDir, `${build.name}.sig`);
	if (!fs.existsSync(sigPath)) {
		console.error(`Missing updater signature: ${sigPath}`);
		process.exit(1);
	}
	const signature = fs.readFileSync(sigPath, 'utf8').trim();
	if (!signature) {
		console.error(`Empty updater signature: ${sigPath}`);
		process.exit(1);
	}
	platforms[target.target] = {
		signature,
		url: `${downloadBaseUrl.replace(/\/+$/, '')}/${build.name}`,
	};
}

const latest = {
	version,
	notes: `Party Player ${releaseId} — see ${releaseUrl}`,
	pub_date: new Date().toISOString(),
	platforms,
};
const output = path.join(assetsDir, 'latest.json');
fs.writeFileSync(output, `${JSON.stringify(latest, null, 2)}\n`);
console.log(`Wrote ${output} (${Object.keys(platforms).length} platforms)`);
