import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync, spawnSync } from 'node:child_process';
import {
	parseReleaseTag,
	resolveBuildVersion,
	tauriConfigOverride
} from './release-version.mjs';

const root = path.resolve(import.meta.dirname, '..');
const script = path.join(root, 'scripts/release-version.mjs');

function run(envOverrides, mode = 'version') {
	const env = { ...process.env };
	delete env.GITHUB_REF_TYPE;
	delete env.GITHUB_REF_NAME;
	delete env.PARTY_RELEASE_TAG;
	delete env.PARTY_PREBUILT_WEB;
	Object.assign(env, envOverrides);
	return spawnSync(process.execPath, [script, mode], {
		cwd: root,
		env,
		encoding: 'utf8'
	});
}

test('release version resolves from semantic release tags', () => {
	assert.deepEqual(parseReleaseTag('v0.2.4'), {
		tag: 'v0.2.4',
		version: '0.2.4',
		versionCode: 2004
	});
	assert.equal(
		execFileSync(process.execPath, [script, 'version'], {
			cwd: root,
			env: { ...process.env, GITHUB_REF_TYPE: 'tag', GITHUB_REF_NAME: 'v1.4.0' },
			encoding: 'utf8'
		}).trim(),
		'1.4.0'
	);
});

test('release version rejects malformed tags instead of guessing', () => {
	for (const bad of ['', '0.2.4', 'v0.2', 'v0.2.4-rc.1', 'v0.2.4+build', 'release-0.2.4']) {
		assert.throws(() => parseReleaseTag(bad), /Invalid release tag/, bad);
		assert.notEqual(run({ GITHUB_REF_TYPE: 'tag', GITHUB_REF_NAME: bad }).status, 0, bad);
	}
});

test('development version falls back to the base manifest version', () => {
	const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'pp-release-version-'));
	try {
		fs.writeFileSync(path.join(dir, 'package.json'), JSON.stringify({ version: '0.2.3' }));
		const resolved = resolveBuildVersion({}, dir);
		assert.deepEqual(resolved, {
			version: '0.2.3',
			versionCode: 2003,
			release: false,
			tag: null
		});
	} finally {
		fs.rmSync(dir, { recursive: true, force: true });
	}
	assert.equal(run({}).stdout.trim(), '0.2.3');
	assert.equal(run({}, 'release').stdout.trim(), '0');
	assert.equal(run({}, 'display').stdout.trim(), '0.2.3-dev');
});

test('PARTY_RELEASE_TAG overrides local development builds and marks them as release', () => {
	const result = run({ PARTY_RELEASE_TAG: 'v0.3.0' }, 'json');
	assert.equal(result.status, 0, result.stderr);
	assert.deepEqual(JSON.parse(result.stdout), {
		version: '0.3.0',
		versionCode: 3000,
		release: true,
		tag: 'v0.3.0'
	});
	assert.equal(run({ PARTY_RELEASE_TAG: 'v0.3.0' }, 'release').stdout.trim(), '1');
	assert.equal(run({ PARTY_RELEASE_TAG: 'v0.3.0' }, 'display').stdout.trim(), 'v0.3.0');
});

test('Tauri config override injects version and optional prebuilt web guard', () => {
	const resolved = { version: '0.2.4', release: true };
	assert.deepEqual(tauriConfigOverride(resolved, false), { version: '0.2.4' });
	assert.deepEqual(tauriConfigOverride(resolved, true), {
		version: '0.2.4',
		build: { beforeBuildCommand: '' }
	});
	const result = run({ PARTY_RELEASE_TAG: 'v0.2.4', PARTY_PREBUILT_WEB: '1' }, 'tauri-config');
	assert.equal(result.status, 0, result.stderr);
	assert.deepEqual(JSON.parse(result.stdout), {
		version: '0.2.4',
		build: { beforeBuildCommand: '' }
	});
});

test('build scripts inject the resolved release version', () => {
	for (const file of [
		'scripts/build-android-apk.sh',
		'scripts/release-build-desktop.sh',
		'scripts/release-sbom.sh'
	]) {
		const text = fs.readFileSync(path.join(root, file), 'utf8');
		assert.match(text, /release-version\.mjs/, file);
	}
	const android = fs.readFileSync(path.join(root, 'scripts/build-android-apk.sh'), 'utf8');
	assert.match(android, /PARTY_PLAYER_VERSION="\$VERSION"/);
	assert.match(android, /PARTY_PLAYER_RELEASE_BUILD/);
	assert.match(android, /tauri-config/);
});

test('release workflow builds and publishes the matrix from tag runs', () => {
	const workflow = fs.readFileSync(path.join(root, '.github/workflows/release.yml'), 'utf8');
	assert.doesNotMatch(workflow, /github\.event\.workflow_run/);
	assert.doesNotMatch(workflow, /^\s{2}workflow_run:/m);
	assert.doesNotMatch(workflow, /release-restage-artifacts/);
	assert.match(workflow, /tags: \["v\*"\]/);
	assert.match(workflow, /verify-source/);
	assert.match(workflow, /just release-assemble/);
	assert.match(workflow, /just release-publish/);
	assert.match(workflow, /pattern: party-player-\*/);
});

test('ci workflow classifies docs-only pushes and keeps fallback to full CI', () => {
	const workflow = fs.readFileSync(path.join(root, '.github/workflows/ci.yml'), 'utf8');
	assert.match(workflow, /github\.event_name == 'push'/);
	assert.match(workflow, /EVENT_BEFORE/);
	assert.match(workflow, /git diff --name-only "\$\{EVENT_BEFORE\}" "\$\{EVENT_SHA\}"/);
	assert.match(workflow, /0000000000000000000000000000000000000000/);
});
