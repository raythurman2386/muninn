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

Downloaded from Google's Maven repository:

```text
https://dl.google.com/dl/android/maven2/com/google/android/gms/play-services-auth/21.2.0/play-services-auth-21.2.0.aar
https://dl.google.com/dl/android/maven2/com/google/android/gms/play-services-base/18.3.0/play-services-base-18.3.0.aar
https://dl.google.com/dl/android/maven2/com/google/android/gms/play-services-basement/18.3.0/play-services-basement-18.3.0.aar
https://dl.google.com/dl/android/maven2/com/google/android/gms/play-services-tasks/18.1.0/play-services-tasks-18.1.0.aar
```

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
