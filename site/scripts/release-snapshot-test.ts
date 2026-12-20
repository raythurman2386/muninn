// Regression test for #507: the committed release snapshot is the download
// page's fallback when the GitHub API is unavailable. Its asset URLs must be
// public browser download links, never API asset endpoints that require auth.
import { readFileSync } from 'node:fs';

interface SnapshotAsset {
  name: string;
  url: string;
}

interface Snapshot {
  tag: string;
  assets: SnapshotAsset[];
}

const snapshot = JSON.parse(
  readFileSync(new URL('../src/data/github-release-snapshot.json', import.meta.url), 'utf8'),
) as Snapshot;

let failed = 0;

if (!/^v\d+\.\d+\.\d+(?:[-+].+)?$/.test(snapshot.tag)) {
  failed += 1;
  console.log(`FAIL snapshot tag is not a release tag: ${snapshot.tag}`);
}

if (snapshot.assets.length === 0) {
  failed += 1;
  console.log('FAIL snapshot has no assets');
}

const expectedPrefix = `https://github.com/raythurman2386/muninn/releases/download/${snapshot.tag}/`;
for (const asset of snapshot.assets) {
  const expected = `${expectedPrefix}${asset.name}`;
  if (asset.url === expected && !asset.url.includes('api.github.com')) {
    console.log(`ok   ${asset.name} -> ${asset.url}`);
  } else {
    failed += 1;
    console.log(`FAIL ${asset.name}: expected ${expected}, got ${asset.url}`);
  }
}

if (failed) {
  console.log(`${failed} release snapshot check(s) failed`);
  process.exit(1);
}
console.log('All release snapshot URL checks passed.');
