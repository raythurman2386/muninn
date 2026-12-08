# Vendored Play services AARs

`scripts/android-build.sh` has no Gradle and no network access, so the Play
services identity API ships in-tree. `SHA256SUMS` is verified before any AAR is
extracted; a byte change must come with a deliberate version bump here.

| Artifact | Version | Why |
| --- | --- | --- |
| `play-services-auth` | 21.2.0 | `Identity`, `AuthorizationRequest`, `AuthorizationResult` |
| `play-services-base` | 18.3.0 | `Api`/`ApiException`, `ConnectionResult`, `GoogleApiActivity` manifest entry |
| `play-services-basement` | 18.3.0 | `Scope`, `Scopes`, `SafeParcelable`, Play services version integer |
| `play-services-tasks` | 18.1.0 | `Task` and the listener interfaces |

One plain jar is vendored separately in `vendor/jar/`:

| Artifact | Version | Why |
| --- | --- | --- |
| `androidx.collection:collection` | 1.0.0 | `ArraySet`/`ArrayMap`, instantiated by `GoogleApiManager` on the authorize path |

`play-services-base`'s POM names it but d8 does not fail on the missing class;
without it the device crashes with `NoClassDefFoundError:
androidx.collection.ArraySet` the first time `Identity.getAuthorizationClient`
touches `GoogleApiManager`. It has no resources and no further dependencies.

Downloaded from Google's Maven repository. The hashes pin the exact bytes the
manifest merger and `SHA256SUMS` were verified against, so a reviewer can
re-download and compare without guessing which build a URL once served:

| Artifact | URL | SHA-256 | SHA-1 |
| --- | --- | --- | --- |
| `play-services-auth` 21.2.0 | `https://dl.google.com/dl/android/maven2/com/google/android/gms/play-services-auth/21.2.0/play-services-auth-21.2.0.aar` | `265b7e3424cd06bc98e8db74a5b84b99ac3a05b56a80ca69319d7835c28316d0` | `5c9597705cf54808c0f55de4366a3ad07c4157d0` |
| `play-services-base` 18.3.0 | `https://dl.google.com/dl/android/maven2/com/google/android/gms/play-services-base/18.3.0/play-services-base-18.3.0.aar` | `94066a46047e3d593eb652383e7767e0630385ecd75133e68c21124aa96b8dc2` | `9c48f9285ba5a7a97a60ef10483a1ebd96fb29dc` |
| `play-services-basement` 18.3.0 | `https://dl.google.com/dl/android/maven2/com/google/android/gms/play-services-basement/18.3.0/play-services-basement-18.3.0.aar` | `6c11ae3eb2dd7f17373f919c4c557a70e4cf891bc0c9b66926a0a6445d654352` | `ac6d9f53fb09f9f0b6b2d3175a38d886e06bfccb` |
| `play-services-tasks` 18.1.0 | `https://dl.google.com/dl/android/maven2/com/google/android/gms/play-services-tasks/18.1.0/play-services-tasks-18.1.0.aar` | `d60575eae39350e6234858bc9d7d775375707ae82a684e6caf7f3e41a12e25a2` | `09841a7984efd142b88e8563a5f99131f24e22e1` |
| `androidx.collection` 1.0.0 | `https://dl.google.com/dl/android/maven2/androidx/collection/collection/1.0.0/collection-1.0.0.jar` | `9c8d117b5c2bc120a1cdfeb857e05b495b16c36013570372a708f7827e3ac9f9` | `42858b26cafdaa69b6149f45dfc2894007bc2c7a` |

`SHA256SUMS` in `vendor/aar/` and `vendor/jar/` is what
`crates/muninn-android/tests/android_build.rs` verifies; a byte change must
come with a deliberate version bump and a refreshed table here.

## Supported manifest subset

`scripts/merge_android_manifests.py` has no Gradle manifest merger behind it, so
it accepts only what these five artifacts actually contain and aborts naming
the file and the offending item for anything else. The supported subset is:

- root `<manifest>`: only the unqualified `package` attribute is tolerated;
  it is dropped (the app manifest owns package, version and SDK levels);
- top level: `<uses-sdk>` (validated, then dropped in favour of the app's
  values), `<uses-permission>` / `<uses-permission-sdk-23>` (only
  `android:name`), and `<application>`;
- `<application>`: no attributes are merged (the app's element wins); its
  children may be `<activity>` (`android:name`, `android:excludeFromRecents`,
  `android:exported`, `android:theme`), `<service>` (`android:name`,
  `android:exported`, `android:permission`, `android:visibleToInstantApps`) or
  `<meta-data>` (`android:name`, `android:value`);
- attributes must be in the `android` namespace; other namespaces (including
  `tools:`) are rejected rather than ignored;
- attribute values must be literals, `@integer/<name>` resolved from the AAR's
  own `res/values/values.xml`, or `@android:<framework resource>` references
  (e.g. `@android:style/Theme.Translucent.NoTitleBar`).

Duplicates are keyed by `(tag, android:name)`. An exact duplicate is harmless
and dropped; a duplicate whose attributes differ fails the build instead of
silently losing attributes. Adding an element, attribute or reference to this
list means updating both the script and this section.

`play-services-auth`'s POM also names `androidx.fragment`, `androidx.loader`,
`play-services-auth-api-phone`, `play-services-auth-base` and
`play-services-fido`. They are not needed for `AuthorizationClient`: d8 resolves
every class reference from the four AARs above and reports no missing classes,
and the identity classes only annotate with `androidx.annotation`, which is
compile-time metadata. Shipping the larger closure would drag AndroidX into an
activity that deliberately has no AndroidX dependency.

## License

Each artifact is Apache-2.0 from Google LLC. They are redistributed unmodified;
the AARs keep their own `META-INF` and license files.

## Scope constant

`DriveScopes.DRIVE_APPDATA` is a constant in the server-side
`google-api-services-drive` client, not in any Play services AAR (the old
`play-services-drive` AAR contains no `DriveScopes` class in any published
version). `MuninnAuthorization.kt` therefore uses the same scope string with
`com.google.android.gms.common.api.Scope`:

```text
https://www.googleapis.com/auth/drive.appdata
```
