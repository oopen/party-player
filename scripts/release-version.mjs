#!/usr/bin/env node
// Resolve the application version for a build.
//
// Release builds take their version from a plain semantic tag (vX.Y.Z). All other
// builds use the base version from package.json and are marked as development builds
// so the UI can display the branch/commit alongside the version.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { versionCodeFor } from './version-lib.mjs';

const root = path.resolve(import.meta.dirname, '..');
const PLAIN_VERSION = /^\d+\.\d+\.\d+$/;

export function parseReleaseTag(raw) {
	const tag = typeof raw === 'string' ? raw.trim() : '';
	const match = /^v(\d+)\.(\d+)\.(\d+)$/.exec(tag);
	if (!match) {
		throw new Error(
			`Invalid release tag '${tag || String(raw)}'. Release tags must use vMAJOR.MINOR.PATCH.`
		);
	}
	const version = `${match[1]}.${match[2]}.${match[3]}`;
	return { tag, version, versionCode: versionCodeFor(version) };
}

export function resolveBuildVersion(env = process.env, rootDir = root) {
	let tag = null;
	if (env.GITHUB_REF_TYPE === 'tag') {
		tag = env.GITHUB_REF_NAME ?? '';
	} else if (env.PARTY_RELEASE_TAG !== undefined) {
		tag = env.PARTY_RELEASE_TAG;
	}
	if (tag !== null) {
		const parsed = parseReleaseTag(tag);
		return {
			version: parsed.version,
			versionCode: parsed.versionCode,
			release: true,
			tag: parsed.tag
		};
	}

	const packagePath = path.join(rootDir, 'package.json');
	const pkg = JSON.parse(fs.readFileSync(packagePath, 'utf8'));
	const version = typeof pkg.version === 'string' ? pkg.version.trim() : '';
	if (!PLAIN_VERSION.test(version)) {
		throw new Error(`package.json version must be plain x.y.z for development builds (got '${version}').`);
	}
	return { version, versionCode: versionCodeFor(version), release: false, tag: null };
}

export function tauriConfigOverride(resolved, prebuiltWeb = false) {
	const config = { version: resolved.version };
	if (prebuiltWeb) config.build = { beforeBuildCommand: '' };
	return config;
}

function main() {
	const mode = process.argv[2] ?? 'version';
	const resolved = resolveBuildVersion();
	switch (mode) {
		case 'version':
			process.stdout.write(`${resolved.version}\n`);
			break;
		case 'version-code':
			process.stdout.write(`${resolved.versionCode}\n`);
			break;
		case 'release':
			process.stdout.write(`${resolved.release ? '1' : '0'}\n`);
			break;
		case 'display':
			process.stdout.write(`${resolved.release ? `v${resolved.version}` : `${resolved.version}-dev`}\n`);
			break;
		case 'tauri-config':
			process.stdout.write(
				`${JSON.stringify(tauriConfigOverride(resolved, process.env.PARTY_PREBUILT_WEB === '1'))}\n`
			);
			break;
		case 'json':
			process.stdout.write(`${JSON.stringify(resolved)}\n`);
			break;
		default:
			console.error(
				'Usage: release-version.mjs [version|version-code|release|display|tauri-config|json]'
			);
			process.exit(2);
	}
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
	try {
		main();
	} catch (error) {
		console.error(error instanceof Error ? error.message : String(error));
		process.exit(1);
	}
}
