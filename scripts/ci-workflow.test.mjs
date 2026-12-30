import test from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import path from 'node:path';

const root = path.resolve(import.meta.dirname, '..');
const classifier = path.join(root, 'scripts/ci-classify-changes.sh');
const releaseSuffix = path.join(root, 'scripts/release-suffix.sh');

function classify(...changedPaths) {
	return execFileSync('bash', [classifier, ...changedPaths], {
		cwd: root,
		encoding: 'utf8'
	}).trim();
}

function suffix(envOverrides) {
	const env = { ...process.env };
	delete env.GITHUB_REF_TYPE;
	delete env.GITHUB_REF_NAME;
	delete env.GITHUB_SHA;
	delete env.RELEASE_COMMIT_SHA;
	Object.assign(env, envOverrides);
	return execFileSync('bash', [releaseSuffix], {
		cwd: root,
		env,
		encoding: 'utf8'
	}).trim();
}

test('docs-only classifier accepts docs, specs and root Markdown only', () => {
	assert.equal(classify(), 'false');
	assert.equal(classify('docs/developer/release-ci.md'), 'true');
	assert.equal(classify('specs/027-ci-pipeline-flow/spec.md'), 'true');
	assert.equal(classify('README.md'), 'true');
	assert.equal(
		classify('docs/a.md', 'specs/027-ci-pipeline-flow/tasks.md', 'CONTRIBUTING.md'),
		'true'
	);
});

test('docs-only classifier rejects code, workflows, nested Markdown and docs/website', () => {
	for (const changedPath of [
		'docs/website/index.html',
		'scripts/release-suffix.sh',
		'.github/workflows/ci.yml',
		'justfile',
		'package.json',
		'Cargo.toml',
		'apps/master/README.md'
	]) {
		assert.equal(classify(changedPath), 'false', changedPath);
	}
	assert.equal(classify('docs/developer/release-ci.md', 'scripts/release-suffix.sh'), 'false');
});

test('release suffix uses tag name for tag builds', () => {
	assert.equal(
		suffix({
			GITHUB_REF_TYPE: 'tag',
			GITHUB_REF_NAME: 'v0.2.1',
			GITHUB_SHA: '0123456789abcdef0123456789abcdef01234567',
			RELEASE_COMMIT_SHA: 'fedcba9876543210fedcba9876543210fedcba98'
		}),
		'v0.2.1'
	);
});

test('release suffix uses RELEASE_COMMIT_SHA over GITHUB_SHA and falls back to GITHUB_SHA', () => {
	assert.equal(
		suffix({ GITHUB_SHA: '0123456789abcdef0123456789abcdef01234567' }),
		'g0123456'
	);
	assert.equal(
		suffix({
			GITHUB_SHA: '0123456789abcdef0123456789abcdef01234567',
			RELEASE_COMMIT_SHA: 'ABCDEF0123456789ABCDEF0123456789ABCDEF01'
		}),
		'gabcdef0'
	);
});

test('release suffix rejects malformed commit overrides', () => {
	for (const badSha of ['', 'not-a-sha', 'abc123', 'xyz1234567']) {
		const env = { ...process.env };
		delete env.GITHUB_REF_TYPE;
		delete env.GITHUB_REF_NAME;
		env.GITHUB_SHA = 'not-a-sha';
		env.RELEASE_COMMIT_SHA = badSha;
		const result = spawnSync('bash', [releaseSuffix], {
			cwd: root,
			env,
			encoding: 'utf8'
		});
		assert.notEqual(result.status, 0, badSha);
		assert.match(result.stderr, /Invalid commit SHA/, badSha);
	}
});
