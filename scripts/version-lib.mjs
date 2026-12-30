import fs from 'node:fs';
import path from 'node:path';

export const workspacePackages = [
	'party-analysis',
	'party-audio',
	'party-core',
	'party-media',
	'party-node',
	'party-player-master',
	'party-server',
	'party-toolchain',
	'party-tunnel',
];

export function versionCodeFor(version) {
	const match = /^(\d+)\.(\d+)\.(\d+)(?:[-+].*)?$/.exec(version);
	if (!match) throw new Error(`Invalid semantic version: ${version}`);
	const [, major, minor, patch] = match.map(Number);
	return major * 1_000_000 + minor * 1_000 + patch;
}

function read(root, rel) {
	return fs.readFileSync(path.join(root, rel), 'utf8');
}

function capture(text, pattern, label) {
	const match = pattern.exec(text);
	if (!match) throw new Error(`Could not find ${label}`);
	return match[1];
}

export function readVersions(root) {
	const cargoToml = read(root, 'Cargo.toml');
	const workspaceVersion = capture(
		cargoToml,
		/\[workspace\.package\][\s\S]*?^version\s*=\s*"([^"]+)"/m,
		'workspace package version in Cargo.toml',
	);
	const tauriCargo = read(root, 'apps/master/src-tauri/Cargo.toml');
	const tauriCargoVersion = capture(
		tauriCargo,
		/^\[package\][\s\S]*?^version\s*=\s*"([^"]+)"/m,
		'Master Tauri package version',
	);
	const rootPackage = JSON.parse(read(root, 'package.json'));
	const masterPackage = JSON.parse(read(root, 'apps/master/package.json'));
	const workspaceJsPackageVersions = {};
	for (const rel of [
		'apps/guest/package.json',
		'packages/ui/package.json',
		'packages/shared/package.json',
	]) {
		const full = path.join(root, rel);
		if (fs.existsSync(full)) {
			workspaceJsPackageVersions[rel] = JSON.parse(fs.readFileSync(full, 'utf8')).version;
		}
	}
	const tauriConf = JSON.parse(read(root, 'apps/master/src-tauri/tauri.conf.json'));
	const androidPropertiesPath = path.join(
		root,
		'apps/master/src-tauri/gen/android/app/tauri.properties',
	);
	let androidVersionName = null;
	let androidVersionCode = null;
	if (fs.existsSync(androidPropertiesPath)) {
		const androidProperties = fs.readFileSync(androidPropertiesPath, 'utf8');
		androidVersionName = capture(
			androidProperties,
			/^tauri\.android\.versionName=(.+)$/m,
			'Android versionName',
		).trim();
		androidVersionCode = Number(
			capture(
				androidProperties,
				/^tauri\.android\.versionCode=(\d+)$/m,
				'Android versionCode',
			),
		);
	}
	const cargoLock = read(root, 'Cargo.lock');
	const lockVersions = {};
	for (const block of cargoLock.split(/\n(?=\[\[package\]\])/)) {
		const name = /^name = "([^"]+)"/m.exec(block)?.[1];
		const version = /^version = "([^"]+)"/m.exec(block)?.[1];
		if (name && version && workspacePackages.includes(name)) lockVersions[name] = version;
	}
	return {
		workspaceVersion,
		tauriCargoVersion,
		rootPackageVersion: rootPackage.version,
		masterPackageVersion: masterPackage.version,
		workspaceJsPackageVersions,
		tauriConfVersion: tauriConf.version,
		androidVersionName,
		androidVersionCode,
		lockVersions,
	};
}

export function collectVersionErrors(state) {
	const errors = [];
	const expected = state.workspaceVersion;
	const checks = [
		['apps/master/src-tauri/Cargo.toml', state.tauriCargoVersion],
		['package.json', state.rootPackageVersion],
		['apps/master/package.json', state.masterPackageVersion],
		['apps/master/src-tauri/tauri.conf.json', state.tauriConfVersion],
	];
	if (state.androidVersionName !== null) {
		checks.push([
			'apps/master/src-tauri/gen/android/app/tauri.properties versionName',
			state.androidVersionName,
		]);
	}
	for (const [label, value] of checks) {
		if (value !== expected) errors.push(`${label}: ${value} (expected ${expected})`);
	}
	for (const [label, value] of Object.entries(state.workspaceJsPackageVersions ?? {})) {
		if (value !== expected) errors.push(`${label}: ${value} (expected ${expected})`);
	}
	for (const name of workspacePackages) {
		const value = state.lockVersions[name];
		if (value !== expected) {
			errors.push(`Cargo.lock ${name}: ${value ?? 'missing'} (expected ${expected})`);
		}
	}
	let expectedCode;
	try {
		expectedCode = versionCodeFor(expected);
	} catch (error) {
		errors.push(String(error.message ?? error));
	}
	if (
		expectedCode !== undefined &&
		state.androidVersionCode !== null &&
		state.androidVersionCode !== expectedCode
	) {
		errors.push(
			`Android versionCode: ${state.androidVersionCode} (expected ${expectedCode} for ${expected})`,
		);
	}
	return errors;
}

function replaceFirst(text, pattern, replacement, label) {
	if (!pattern.test(text)) throw new Error(`Could not update ${label}`);
	return text.replace(pattern, replacement);
}

export function writeVersions(root, version) {
	const code = versionCodeFor(version);
	const updates = [
		{
			file: 'Cargo.toml',
			apply: (text) =>
				replaceFirst(
					text,
					/(\[workspace\.package\][\s\S]*?^version\s*=\s*")[^"]+(")/m,
					`$1${version}$2`,
					'workspace version in Cargo.toml',
				),
		},
		{
			file: 'apps/master/src-tauri/Cargo.toml',
			apply: (text) =>
				replaceFirst(
					text,
					/(^\[package\][\s\S]*?^version\s*=\s*")[^"]+(")/m,
					`$1${version}$2`,
					'Master Tauri version in Cargo.toml',
				),
		},
		{
			file: 'package.json',
			apply: (text) =>
				replaceFirst(text, /("version"\s*:\s*")[^"]+(")/, `$1${version}$2`, 'root package.json'),
		},
		{
			file: 'apps/master/package.json',
			apply: (text) =>
				replaceFirst(
					text,
					/("version"\s*:\s*")[^"]+(")/,
					`$1${version}$2`,
					'Master package.json',
				),
		},
		...['apps/guest/package.json', 'packages/ui/package.json', 'packages/shared/package.json'].map(
			(file) => ({
			file,
			optional: true,
				apply: (text) =>
					replaceFirst(text, /("version"\s*:\s*")[^"]+(")/, `$1${version}$2`, `${file} version`),
			})
		),
		{
			file: 'apps/master/src-tauri/tauri.conf.json',
			apply: (text) =>
				replaceFirst(text, /("version"\s*:\s*")[^"]+(")/, `$1${version}$2`, 'tauri.conf.json'),
		},
		{
			file: 'apps/master/src-tauri/gen/android/app/tauri.properties',
			optional: true,
			apply: (text) => {
				let next = replaceFirst(
					text,
					/^tauri\.android\.versionName=.*$/m,
					`tauri.android.versionName=${version}`,
					'Android versionName',
				);
				next = replaceFirst(
					next,
					/^tauri\.android\.versionCode=\d+$/m,
					`tauri.android.versionCode=${code}`,
					'Android versionCode',
				);
				return next;
			},
		},
		{
			file: 'Cargo.lock',
			apply: (text) =>
				text.replace(/\[\[package\]\][\s\S]*?(?=\n\[\[package\]\]|\s*$)/g, (block) => {
					const name = /^name = "([^"]+)"/m.exec(block)?.[1];
					if (!name || !workspacePackages.includes(name)) return block;
					return block.replace(/^version = "[^"]+"/m, `version = "${version}"`);
				}),
		},
	];

	for (const update of updates) {
		const full = path.join(root, update.file);
		if (!fs.existsSync(full)) {
			if (update.optional) continue;
			throw new Error(`Missing version manifest: ${update.file}`);
		}
		const before = fs.readFileSync(full, 'utf8');
		const after = update.apply(before);
		fs.writeFileSync(full, after);
	}
	return { version, versionCode: code };
}
