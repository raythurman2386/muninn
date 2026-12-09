// Asset-name classification for the /download/ page.
// Kept in its own module so it can be unit-tested without loading the
// GitHub release snapshot.

export type AssetKind = 'archive' | 'deb' | 'checksums' | 'sigstore' | 'other';
export type OsFamily = 'linux' | 'macos' | 'windows' | 'other';

export function classifyAsset(name: string): { kind: AssetKind; cardId: string | null } {
  const lower = name.toLowerCase();
  if (lower === 'checksums.txt') return { kind: 'checksums', cardId: null };
  if (lower.endsWith('.sigstore.json') || lower.includes('sigstore')) return { kind: 'sigstore', cardId: null };

  const deb = lower.endsWith('.deb');
  const archive = lower.endsWith('.tar.gz') || lower.endsWith('.zip') || lower.endsWith('.tgz');

  let os: OsFamily | null = null;
  let arch: string | null = null;

  // Windows Store packages spell the architecture `x64`, not `x86_64`.
  if (
    /(^|[_-])(amd64)([_-]|\.|$)/.test(lower) ||
    /x86_64/.test(lower) ||
    /(^|[_-])x64([_-]|\.|$)/.test(lower)
  )
    arch = 'x86_64';
  else if (/(^|[_-])(arm64|aarch64)([_-]|\.|$)/.test(lower)) arch = 'aarch64';

  // Every AppImage is for Linux; the catalog asks that the file name not
  // contain "linux", so new assets look like Muninn-0.13.0-x86_64.AppImage.
  const appimage = lower.endsWith('.appimage');
  if (deb || appimage) os = 'linux';
  else if (/_linux_/.test(lower) || lower.includes('linux')) os = 'linux';
  else if (/_macos_/.test(lower) || /_darwin_/.test(lower) || lower.includes('macos')) os = 'macos';
  else if (
    /_windows_/.test(lower) ||
    /_win(64|32)?_/.test(lower) ||
    lower.includes('windows') ||
    lower.endsWith('.msix')
  )
    os = 'windows';

  if (!os || !arch) {
    const kind: AssetKind = deb ? 'deb' : archive ? 'archive' : 'other';
    const cardId = os || arch ? `${os ?? 'other'}-${arch ?? 'unknown'}` : null;
    return { kind, cardId };
  }

  return { kind: deb ? 'deb' : archive ? 'archive' : 'other', cardId: `${os}-${arch}` };
}
