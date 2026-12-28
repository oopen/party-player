#!/usr/bin/env node
// Build the machine-readable release manifest consumed by the oOpen app page.
// Usage:
//   node scripts/generate-release-manifest.mjs <assets-dir> <release-id> <commit> <repo-url> <release-url> [download-url]
// Example:
//   node scripts/generate-release-manifest.mjs release-assets v0.1.0 <sha> \
//     https://github.com/oOpen/party-player \
//     https://github.com/oOpen/party-player/releases/tag/v0.1.0 \
//     https://github.com/oOpen/party-player/releases/download/v0.1.0
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';

const [assetsArg, releaseId, commit, repoUrl, releaseUrl, downloadUrl] = process.argv.slice(2);
if (!assetsArg || !releaseId || !commit || !repoUrl || !releaseUrl) {
	console.error(
		'Usage: generate-release-manifest.mjs <assets-dir> <release-id> <commit> <repo-url> <release-url> [download-url]',
	);
	process.exit(1);
}
if (!/^[A-Za-z0-9._-]+$/.test(releaseId)) {
	console.error(`Invalid release id: ${releaseId}`);
	process.exit(1);
}

const assetsDir = path.resolve(assetsArg);
const repoRoot = path.resolve(import.meta.dirname, '..');
const rootPackage = JSON.parse(fs.readFileSync(path.join(repoRoot, 'package.json'), 'utf8'));

const ARTIFACT_TARGETS = {
	'linux-amd64': { platform: 'linux', arch: 'amd64', order: 10 },
	'linux-arm64': { platform: 'linux', arch: 'arm64', order: 20 },
	'windows-x64': { platform: 'windows', arch: 'x64', order: 30 },
	'windows-arm64': { platform: 'windows', arch: 'arm64', order: 40 },
	'android-arm64': { platform: 'android', arch: 'arm64-v8a', order: 50 },
	'android-armv7': { platform: 'android', arch: 'armeabi-v7a', order: 60 },
	'android-x86_64': { platform: 'android', arch: 'x86_64', order: 70 },
	'android-x86': { platform: 'android', arch: 'x86', order: 80 },
};
const TARGET_KEYS = Object.keys(ARTIFACT_TARGETS).sort((a, b) => b.length - a.length);

function classify(name) {
	const prefix = 'party-player-master-';
	if (!name.startsWith(prefix)) return null;
	const rest = name.slice(prefix.length);
	for (const key of TARGET_KEYS) {
		const targetPrefix = `${key}-`;
		if (!rest.startsWith(targetPrefix)) continue;
		const tail = rest.slice(targetPrefix.length);
		if (!tail.startsWith(releaseId)) continue;
		const extension = tail.slice(releaseId.length);
		let kind;
		if (extension === '-setup.exe') kind = 'nsis';
		else if (extension === '' || extension === '.exe') kind = 'binary';
		else if (extension === '.AppImage') kind = 'appimage';
		else if (extension === '.apk') kind = 'apk';
		else continue;
		return { ...ARTIFACT_TARGETS[key], kind };
	}
	return null;
}

const files = fs
	.readdirSync(assetsDir, { withFileTypes: true })
	.filter((entry) => entry.isFile())
	.map((entry) => entry.name)
	.filter((name) => !name.startsWith('SHA256SUMS') && !name.endsWith('-release.json'))
	.sort();

const builds = [];
for (const name of files) {
	const target = classify(name);
	if (!target) continue;
	const bytes = fs.readFileSync(path.join(assetsDir, name));
	const sha256 = crypto.createHash('sha256').update(bytes).digest('hex');
	const build = {
		name,
		platform: target.platform,
		arch: target.arch,
		kind: target.kind,
		size: bytes.length,
		sha256,
	};
	if (downloadUrl) build.url = `${downloadUrl.replace(/\/+$/, '')}/${name}`;
	builds.push({ build, order: target.order });
}
builds.sort((left, right) => left.order - right.order || left.build.name.localeCompare(right.build.name));

const expectedKinds = [
	['linux', 'amd64', 'binary'],
	['linux', 'amd64', 'appimage'],
	['linux', 'arm64', 'binary'],
	['linux', 'arm64', 'appimage'],
	['windows', 'x64', 'binary'],
	['windows', 'x64', 'nsis'],
	['windows', 'arm64', 'binary'],
	['windows', 'arm64', 'nsis'],
	['android', 'arm64-v8a', 'apk'],
	['android', 'armeabi-v7a', 'apk'],
	['android', 'x86_64', 'apk'],
	['android', 'x86', 'apk'],
];
for (const [platform, arch, kind] of expectedKinds) {
	if (!builds.some(({ build }) => build.platform === platform && build.arch === arch && build.kind === kind)) {
		console.error(`Missing expected build in manifest: ${platform}/${arch}/${kind}`);
		process.exit(1);
	}
}

const sbomFile = `sbom-${releaseId}.cdx.json`;
if (!fs.existsSync(path.join(assetsDir, sbomFile))) {
	console.error(`Missing SBOM asset: ${sbomFile}`);
	process.exit(1);
}

const tag = /^v\d/.test(releaseId) ? releaseId : null;
const manifest = {
	schema_version: 1,
	app: 'party-player',
	release_id: releaseId,
	tag,
	version: tag ? releaseId.replace(/^v/, '') : rootPackage.version,
	commit,
	repository: repoUrl,
	release_url: releaseUrl,
	published_at: new Date().toISOString(),
	checksums_file: `SHA256SUMS-${releaseId}`,
	sbom_file: sbomFile,
	builds: builds.map(({ build }) => build),
};

const manifestName = `party-player-${releaseId}-release.json`;
fs.writeFileSync(path.join(assetsDir, manifestName), `${JSON.stringify(manifest, null, 2)}\n`);
console.log(`Wrote ${path.join(assetsDir, manifestName)} (${manifest.builds.length} builds)`);
