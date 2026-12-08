# Vendored bundletool

`scripts/android-build.sh --bundle` assembles a base module zip in the layout
bundletool expects, then runs this pinned jar to produce an Android App Bundle
(`.aab`). The AAB is signed with `jarsigner` and the long-lived upload key;
`apksigner` cannot sign app bundles. The build never downloads bundletool.

| Artifact | Version | URL | SHA-256 |
| --- | --- | --- | --- |
| `bundletool-all-1.18.3.jar` | 1.18.3 | `https://github.com/google/bundletool/releases/download/1.18.3/bundletool-all-1.18.3.jar` | `a099cfa1543f55593bc2ed16a70a7c67fe54b1747bb7301f37fdfd6d91028e29` |

The jar is the official release asset linked from
<https://developer.android.com/studio/command-line/bundletool>. `SHA256SUMS`
is verified before the jar runs; a byte change must come with a deliberate
version bump and a refreshed table here.

bundletool 1.17+ defaults generated APKs to 16 KB page alignment, which matches
the NDK r28+ native library the build checks. `docs/android.md` records the
Play distribution flow and the upload-key warning.
