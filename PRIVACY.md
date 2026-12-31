# Privacy Policy

Effective date: December 7, 2026

Muninn is a local-first notes app made by Raymond Thurman, doing business as Ravenwood Software. This policy describes what happens when you use the desktop or Android app, when you use optional sync, when you visit the Muninn website, and when you join the Early access list.

## Notes stay on your device

We do not host your notes on a Muninn server.

On a computer, Muninn stores your notes as Markdown files in a folder you choose. You can read them with any editor, copy them, or keep them in version control. Muninn also keeps local version-history snapshots and recovery copies in its app state directory (never in the vault); deleting that directory drops them, and locking a note removes its plaintext local history.

On Android, notes live in the app's private storage on your phone by default. They are not a folder you can browse in the Files app. Uninstalling Muninn deletes that on-device vault. Android Auto Backup is off, so the system does not upload your notes. You can instead choose a folder of your own, described next.

### Android optional folder vault

You can choose a folder of your own for the notes, using Android's own folder picker. That is opt-in: the app's private vault remains the default, and you can switch back at any time in Settings, Vaults. When you use it, the following changes apply, and nothing else in this policy does:

- Muninn reads and writes your Markdown files in the folder you chose, so the files are visible to you in the Files app and to apps you give access to that folder. Android grants Muninn access to that one folder, not to the rest of your storage.
- Android gives Muninn a permission for that folder and remembers it across restarts. Muninn stores the folder's address, its display name, the app that provides it, the last permission state and the last time you opened it, in its settings file on the device. A note's unsaved recovery copy is stored inside the app's private storage, not in your folder, and is deleted with the app.
- Removing the folder from Muninn releases that permission. It never deletes your files; they stay where they are until you delete them.
- Uninstalling Muninn does not delete a folder you picked. The app's permission goes with the uninstall, so a reinstall asks you to pick the folder again. The app's own private vault, by contrast, is deleted on uninstall.
- Android may withdraw the permission if the folder is moved or deleted. Muninn then asks you to choose the folder again and shows the notes as unavailable rather than guessing. Tapping Refresh re-reads the folder and its permission.
- A folder served by a cloud provider is not supported as a live vault. Google Drive is used through optional sync, not as a picked folder, and OneDrive is limited to import and export.
- Sync is not offered for a picked folder in this release, because the sync engine needs a local path and atomic renames that Android's folder access does not provide. The Sync tab says so. All other statements here still apply: no Muninn account, no upload of your notes to us, no automatic backup, and the same optional Drive, GitHub or Tailscale sync choices you make yourself for app vaults.

If you lock a note with its own password, its file is ciphertext on disk, in backups and in the
connected sync store: Muninn uploads the envelope bytes and never the body. Muninn keeps only the
derived key in memory, for 15 idle minutes after the note is last used, and holds no escrow, reset
or recovery key. Losing the password loses the note. Some metadata stays visible by design: the
filename (title), folder, file size and modification time.

## Optional image text recognition

Recognize text in images is off until you turn it on in Settings. When it is on, Muninn reads printed text from image attachments on your device. Image OCR text is stored in the app's local data, not in the vault, and it is not synced. The same setting also allows importing a scanned PDF to save its recognized text as an ordinary note in the vault; that note follows the vault's sharing and sync rules.

The OCR models are not included in the app. Muninn downloads them only when you press Download OCR models. That download sends no notes and no vault data. The model weights are licensed CC BY-SA 4.0 by Robert Knight (ocrs). On Android the models are stored in the app's private storage. Background recognition on Android waits until the phone is charging and the battery is at least 20%, unless you press Recognize now.

## Optional sync

Sync is off until you connect it. You choose whether to sync, and you can disconnect at any time.

On a computer, you can sync a vault with Google Drive, a GitHub repository, or another device on your Tailscale network. The web app can use Google Drive or GitHub. On Android, optional Google Drive sync is the sync method offered in this release.

### Google Drive

If you connect Google Drive, Muninn asks only for access to this app's hidden app folder in Drive (`drive.appdata`). Muninn cannot see, read, or change the rest of your Drive files. The sync store is not visible in the Drive website. It counts against your Google storage. The files go to your own Google account over HTTPS. They are not sent to a Muninn or Ravenwood server, and we cannot read them.

On Android, you sign in with Google on the device. The app requests the same `drive.appdata` scope. It does not ask for access to the rest of your Drive, and it does not request email or profile scopes.

In the app, Disconnect removes the saved sign-in tokens and turns Drive sync off. That does not delete the notes on your device, and it does not by itself delete the copy in Drive. If you revoke Muninn's access in your Google Account (under the apps that have access to your account), Google deletes that hidden store. The notes on your devices are not deleted.

### GitHub

If you connect GitHub, you install the Muninn Sync GitHub App on one repository you choose and sign in with GitHub. Muninn can only read and write files in that repository. Use a private repository. A public repository would make your notes public.

### Tailscale

If you use Tailscale sync, traffic stays on your private tailnet. A shared key is stored in your device's credential store, not in Muninn settings. Turning on Tailscale HTTPS can list a device's name in public Certificate Transparency logs, which is how Tailscale HTTPS certificates work.

## Credentials

Sign-in tokens and the Tailscale key stay on your device. On a computer they are stored in the operating system's credential store (such as Keychain, Credential Manager, or Secret Service). On Android they also stay on the device. They are not saved in settings files or notes.

## What we do not collect

Muninn does not create a Muninn account, and the app does not send your notes or usage data to us. Google, GitHub, and Tailscale may keep their own records of sign-in and API use under their policies.

## Update check

The desktop, Linux, macOS, and Windows apps can check whether a newer release exists. This check is on by default and can be turned off in Settings; turning it off makes no request at all. The Android app does not run this check. Android updates come through Google Play.

When the check runs, the app asks GitHub's public releases API for the latest release of `raythurman2386/muninn`. After a successful check Muninn waits about a day, plus a small random delay, before checking again; after a failed check it backs off from one hour, doubling up to one day. The request carries `User-Agent: muninn/<version>`, `Accept: application/vnd.github+json`, `X-GitHub-Api-Version: 2022-11-28`, and an ETag so an unchanged release is answered with a 304. It does not send a token, an account, a vault path, note text, settings, or any usage data, and it has no request body. Only the release's tag, draft/prerelease flags, and page URL are read; the release notes are not stored or logged. Muninn never downloads or installs anything from this check itself.

If you choose Update in the release banner, Muninn downloads the release asset for this install (a tarball or AppImage) from GitHub, verifies its SHA-256 against `checksums.txt`, and verifies the signature with `cosign` or `gh` when either is installed. It then replaces the installed binary and keeps one previous copy for rollback. The download carries no token, vault path, note text, settings, or usage data, and the update never touches `~/.config/muninn`, sync state or a vault.

GitHub sees the request's IP address and user agent and handles the request under its own privacy policy. The check is skipped in tests and headless runs unless a test explicitly enables it.

## Website

The Muninn website at https://muninn.ravenwoodsoftware.dev is served through Cloudflare, which proxies the site and caches it on a CDN. Cloudflare sees visitor IP addresses and request metadata such as the requested URL and user agent. Cloudflare's email address obfuscation is on, so email addresses in the pages Cloudflare serves are rewritten to make them harder for scrapers to harvest.

The site uses Umami, an analytics tool we host ourselves at https://umami-app.ravenwoodsoftware.dev, to count visits. The script we load from that host does not set cookies. It sends a page-view event to that same host with the page URL, referrer, title, screen size, language, and hostname. This is only on the website. It is not part of the desktop or Android app, and the app still does not send your notes or usage data to us.

## Early access list

The website has an optional Early access form at https://muninn.ravenwoodsoftware.dev/waitlist/. If you sign up:

What we collect: your email address only. The form has no name field. Listmonk, the mailing-list tool we use, fills in a display name from the part of your address before the @.

Why: to email you about Muninn launches and major releases. We do not use it for anything else.

Double opt-in: we send one confirmation email. You are not on the list until you click the link in it.

Where it is stored: in Listmonk, which we host ourselves on our own server, together with your subscription status and the times you signed up and confirmed. We do not record the IP address you confirm from, and emails to this list do not use tracking pixels or tracked links.

Spam protection: the form uses Cloudflare Turnstile to check that a person is signing up. Turnstile runs in your browser, and Cloudflare processes your IP address and browser signals to issue the check, under [Cloudflare's privacy policy](https://www.cloudflare.com/privacypolicy/) and its [Turnstile privacy addendum](https://www.cloudflare.com/turnstile-privacy-policy/). Our signup service keeps rate-limit counters in memory only, keyed by a hash of your IP address (for an IPv6 address, of its /64 network prefix) and by a hash of your email address; they are discarded when idle, when the service restarts, or to make room for newer entries. It does not write your IP address or email address to disk or to its logs.

Server logs: like any web server, our server keeps short-lived technical logs for the website, the signup service, and Listmonk, including when you click the confirmation link. They can include request details such as the time, URL, user agent, and an IP address. They are rotated automatically and are not used to build a profile of you.

Email delivery: the confirmation email and any list emails are sent through our email provider, which processes your address to deliver them.

Retention: signups that are still unconfirmed after 30 days are deleted by a regular cleanup in Listmonk. The cleanup first removes the unconfirmed subscription, then deletes email addresses that are no longer on any list, so the address itself is removed. Confirmed addresses are kept until you unsubscribe or the Early access list ends.

Unsubscribe, export, and delete: every email has an unsubscribe link. To get a copy of your data or have it deleted, use the contact details below.

We do not sell or share the list.

## Contact

Questions or requests: open an issue at https://github.com/raythurman2386/muninn or email raymondthurman5@gmail.com.
