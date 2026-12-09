// Unit test for classifyAsset: old and new AppImage names must land on the
// same Linux cards, and non-linux assets must not.
import { classifyAsset } from '../src/lib/classify-asset.ts';

let failed = 0;

function check(
  name: string,
  expected: { kind: string; cardId: string | null },
): void {
  const got = classifyAsset(name);
  const ok = got.kind === expected.kind && got.cardId === expected.cardId;
  if (ok) {
    console.log(`ok   ${name} -> ${got.kind} ${got.cardId}`);
  } else {
    failed += 1;
    console.log(
      `FAIL ${name}: expected ${expected.kind} ${expected.cardId}, got ${got.kind} ${got.cardId}`,
    );
  }
}

// Historical name through v0.12.0, and the catalog-friendly name used from
// this change onward, both architectures.
check('muninn_v0.12.0_linux_x86_64.AppImage', {
  kind: 'other',
  cardId: 'linux-x86_64',
});
check('Muninn-0.13.0-x86_64.AppImage', { kind: 'other', cardId: 'linux-x86_64' });
check('muninn_v0.12.0_linux_aarch64.AppImage', {
  kind: 'other',
  cardId: 'linux-aarch64',
});
check('Muninn-0.13.0-aarch64.AppImage', { kind: 'other', cardId: 'linux-aarch64' });

// Neighbours that must keep their previous classification.
check('muninn_v0.12.0_linux_x86_64.tar.gz', {
  kind: 'archive',
  cardId: 'linux-x86_64',
});
check('muninn_0.12.0-1_amd64.deb', { kind: 'deb', cardId: 'linux-x86_64' });
check('muninn_v0.12.0_macos_aarch64.tar.gz', {
  kind: 'archive',
  cardId: 'macos-aarch64',
});
check('muninn_v0.12.0_windows_x86_64.zip', {
  kind: 'archive',
  cardId: 'windows-x86_64',
});
// Store packages use `x64` and the `.msix` extension, with no "windows" in
// the name; they still belong on the Windows card.
check('Muninn-0.16.1.0-x64-unsigned-store.msix', {
  kind: 'other',
  cardId: 'windows-x86_64',
});
check('checksums.txt', { kind: 'checksums', cardId: null });
check('checksums.txt.sigstore.json', { kind: 'sigstore', cardId: null });
check('Muninn-0.13.0-x86_64.AppImage.zsync', { kind: 'other', cardId: 'other-x86_64' });

if (failed) {
  console.log(`${failed} classifyAsset check(s) failed`);
  process.exit(1);
}
console.log('All classifyAsset checks passed.');
