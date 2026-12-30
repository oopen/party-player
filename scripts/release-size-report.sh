#!/usr/bin/env bash
# Report staged or assembled release artifact byte sizes.
# Writes a Markdown table to stdout, optionally appends it to $GITHUB_STEP_SUMMARY,
# and writes a machine-readable size-report.json under the report directory.
# Usage: scripts/release-size-report.sh <dir> [report-dir]
set -euo pipefail

if [[ $# -lt 1 || $# -gt 2 ]]; then
  echo "Usage: $0 <dir> [report-dir]" >&2
  exit 2
fi

target_dir="$1"
report_dir="${2:-build/size-report}"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if [[ ! -d "$target_dir" ]]; then
  echo "Size report directory does not exist: $target_dir" >&2
  exit 1
fi
if ! command -v node >/dev/null 2>&1; then
  echo "node is required to generate the release size report" >&2
  exit 1
fi

mkdir -p "$report_dir"
TARGET_DIR="$target_dir" REPORT_DIR="$report_dir" node - <<'NODE'
const fs = require('node:fs');
const path = require('node:path');

const targetDir = path.resolve(process.env.TARGET_DIR);
const reportDir = path.resolve(process.env.REPORT_DIR);
const files = [];

function walk(dir, prefix) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const rel = prefix ? `${prefix}/${entry.name}` : entry.name;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      walk(full, rel);
    } else if (entry.isFile()) {
      files.push({ name: rel, bytes: fs.statSync(full).size });
    }
  }
}

walk(targetDir, '');
files.sort((left, right) => left.name.localeCompare(right.name));

const totalBytes = files.reduce((sum, file) => sum + file.bytes, 0);
const relativeDir = path.relative(process.cwd(), targetDir) || '.';
const report = {
  schema_version: 1,
  directory: relativeDir.replace(/\\/g, '/'),
  file_count: files.length,
  total_bytes: totalBytes,
  files,
};

const reportPath = path.join(reportDir, 'size-report.json');
fs.writeFileSync(reportPath, `${JSON.stringify(report, null, 2)}\n`);

const mib = (bytes) => (bytes / (1024 * 1024)).toFixed(2);
const lines = [
  `## Release artifact sizes: \`${report.directory}\``,
  '',
  `- Files: **${report.file_count}**`,
  `- Total: **${report.total_bytes} bytes** (${mib(report.total_bytes)} MiB)`,
  '',
  '| File | Bytes | MiB |',
  '| --- | ---: | ---: |',
  ...files.map((file) => `| \`${file.name}\` | ${file.bytes} | ${mib(file.bytes)} |`),
  '',
];
const markdown = lines.join('\n');
process.stdout.write(`${markdown}\n`);

if (process.env.GITHUB_STEP_SUMMARY) {
  fs.appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${markdown}\n`);
}
console.log(`Wrote ${reportPath}`);
NODE
