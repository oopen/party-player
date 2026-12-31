#!/usr/bin/env node
// Update every application version manifest consistently.
// Usage: node scripts/bump-version.mjs <major.minor.patch>
import path from 'node:path';
import { collectVersionErrors, readVersions, writeVersions } from './version-lib.mjs';

const root = path.resolve(import.meta.dirname, '..');
const version = process.argv[2];
if (!version) {
	console.error('Usage: node scripts/bump-version.mjs <major.minor.patch>');
	process.exit(2);
}
if (!/^\d+\.\d+\.\d+$/.test(version)) {
	console.error(`Version must be plain semantic version x.y.z (got: ${version})`);
	process.exit(2);
}

const result = writeVersions(root, version);
const errors = collectVersionErrors(readVersions(root));
if (errors.length > 0) {
	for (const error of errors) console.error(error);
	process.exit(1);
}
console.log(`Updated base development version to ${result.version} (Android versionCode ${result.versionCode}).`);
console.log('Release builds take their version from the pushed vX.Y.Z tag; this bump is optional.');
