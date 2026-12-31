#!/usr/bin/env node
// Generate a CycloneDX 1.5 JSON SBOM from Cargo.lock and pnpm-lock.yaml.
// Usage: node scripts/generate-sbom.mjs > sbom.cdx.json
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';

const root = path.resolve(process.argv[2] ?? path.join(import.meta.dirname, '..'));
const appPkg = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'));
const appVersion =
	typeof process.env.PARTY_PLAYER_VERSION === 'string' && process.env.PARTY_PLAYER_VERSION.trim()
		? process.env.PARTY_PLAYER_VERSION.trim()
		: appPkg.version;
const components = [];
const seen = new Set();

function addComponent(type, name, version, extra = {}) {
	const key = `${type}:${name}@${version}`;
	if (!version || seen.has(key)) return;
	seen.add(key);
	components.push({ type, name, version, ...extra });
}

// Rust crates from Cargo.lock (no registry/network access required).
const cargoLock = fs.readFileSync(path.join(root, 'Cargo.lock'), 'utf8');
let cargoPackage = null;
function flushCargoPackage() {
	if (!cargoPackage?.name || !cargoPackage?.version) return;
	const { name, version } = cargoPackage;
	addComponent('library', name, version, {
		purl: `pkg:cargo/${encodeURIComponent(name)}@${encodeURIComponent(version)}`
	});
}
for (const line of cargoLock.split(/\r?\n/)) {
	if (line.trim() === '[[package]]') {
		flushCargoPackage();
		cargoPackage = {};
		continue;
	}
	if (!cargoPackage) continue;
	const match = line.match(/^(name|version) = "(.*)"$/);
	if (match) cargoPackage[match[1]] = match[2];
}
flushCargoPackage();

// npm packages from pnpm-lock.yaml (packages + snapshots sections).
const lockPath = path.join(root, 'pnpm-lock.yaml');
if (fs.existsSync(lockPath)) {
	const lines = fs.readFileSync(lockPath, 'utf8').split(/\r?\n/);
	let inSection = false;
	for (const line of lines) {
		if (/^[^\s]/.test(line)) {
			inSection = line.startsWith('packages:') || line.startsWith('snapshots:');
			continue;
		}
		if (!inSection) continue;
		const match = line.match(/^ {2}'?(@?[^'\s][^:]*?)'?:\s*$/);
		if (!match) continue;
		const spec = match[1];
		const at = spec.lastIndexOf('@');
		if (at <= 0) continue;
		const name = spec.slice(0, at);
		const version = spec.slice(at + 1).replace(/\(.*$/, '');
		const purlName = name.startsWith('@')
			? `%40${encodeURIComponent(name.slice(1)).replace(/%2F/gi, '/')}`
			: encodeURIComponent(name);
		addComponent('library', name, version, {
			purl: `pkg:npm/${purlName}@${encodeURIComponent(version)}`
		});
	}
}
components.sort((a, b) => `${a.name}@${a.version}`.localeCompare(`${b.name}@${b.version}`));

const serial = crypto
	.createHash('sha256')
	.update(`${appPkg.name}@${appVersion}:${components.length}`)
	.digest('hex');
const uuid = `${serial.slice(0, 8)}-${serial.slice(8, 12)}-4${serial.slice(13, 16)}-8${serial.slice(17, 20)}-${serial.slice(20, 32)}`;

const bom = {
	bomFormat: 'CycloneDX',
	specVersion: '1.5',
	serialNumber: `urn:uuid:${uuid}`,
	version: 1,
	metadata: {
		timestamp: new Date().toISOString(),
		tools: [
			{
				vendor: 'oOpen',
				name: 'party-player-generate-sbom',
				version: '1.0.0'
			}
		],
		component: {
			type: 'application',
			name: appPkg.name,
			version: appVersion,
			licenses: [{ license: { id: 'AGPL-3.0-or-later' } }]
		}
	},
	components
};
process.stdout.write(`${JSON.stringify(bom, null, 2)}\n`);
