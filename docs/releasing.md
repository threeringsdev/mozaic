# Releasing Mozaic

Pushing a tag such as `v0.2.0` to `threeringsdev/mozaic` makes a signed, notarized DMG on GitHub Actions (`.github/workflows/release.yml`) and puts it in a draft release. You publish the draft. What the app is signed as is in `app/packaging/release.json`.

## Make a release

1. Pick a commit on `main` whose checks passed. The version is the tag without its `v`: `0.2.0`, or `0.2.0-rc.1` for a release candidate. Nothing in the repository has to change.
2. Tag it and push the tag. Only the organization's owners can push a tag that starts with `v`:

   ```sh
   git fetch origin
   git tag v0.2.0-rc.1 origin/main
   MOZAIC_PUSH_CHECKS=ci git push origin v0.2.0-rc.1
   ```

3. Wait for the **Build** job, then approve the `release` environment in the run. The **Sign and notarize** job signs the app, has Apple notarize the app and the DMG, checks every signature, and starts the app's daemon once.
4. Open the draft on the releases page. It has the DMG, a zip of the app, `manifest.json`, and `SHA256SUMS`, with notes on installing it above the list of changes. A tag with a `-`, such as `v0.2.0-rc.1`, is marked as a prerelease.
5. Install the DMG on a Mac and try it, then publish the draft.
6. Publish a release candidate some days before the version it leads to, so [extension authors](extensions/releases.md) can try their extensions on it. Its notes list which extensions' versions changed since the last stable release.

The **Build** job stops when an extension changed since the last stable release without the version it needs, and says what to do. Until there is a stable release it compares with nothing. It doesn't look at the shared files in `wit/`, such as `ui.wit`. What else it can't see is in [the extension guide](extensions/reference.md#changing-a-shape-versions-and-upcasters).

When a run fails for a reason outside the repository, such as Apple's service being down, run its failed jobs again. If **Draft the release** is the one that failed, first delete the draft it may have left. When something has to be fixed, fix it on `main` and make a new tag. Don't move a tag. If the run that failed was for a stable version, such as `v0.2.0`, delete its tag on GitHub and on your Mac before you make the new one. Otherwise the **Build** job compares the new version with the one nobody got, and misses what changed before it.

## Try the workflow without a release

Push any commit to a branch that starts with `release-try/`:

```sh
MOZAIC_PUSH_CHECKS=ci git push origin HEAD:release-try/<name>
```

It builds version `0.0.0-try.<run number>`, signs it without a certificate but with the hardened runtime a release has, and starts its daemon. It uses no secrets and makes no release. Once the workflow is on `main` you can also start a try with **Run workflow** on the Actions page. Delete the branch when you are done.

## Go back to an earlier version

`mozaic-update`, the helper inside the app, keeps the version an update replaced, with its data as it was then. **App update**, at the top of the window, goes back to it. Every release's notes also have the command, which works when Mozaic doesn't open:

```sh
helper=/Applications/Mozaic.app/Contents/Resources/sdk/target/release/mozaic-update
$helper go-back
```

It asks first, then restarts Mozaic in the earlier version. The version you leave is put aside with its conversations, workspaces, and settings, and isn't installed again by itself. What extensions keep in their own folders, and the files in your projects, stay as they are.

**App update** also lists what you put aside, to return to it or delete it for good. In Terminal, `$helper status` lists everything that is kept, each with its `id`:

```sh
$helper go-back <id>
$helper forget <id>
```

The next update replaces what the last one kept. It never deletes what a go-back put aside: only `forget` does. What happened is in `~/Library/Logs/Mozaic/update.log`. A version you replaced by dragging in a new app isn't kept.

## The secrets

Releases need five secrets, all in the repository's `release` environment. Only a tag that starts with `v` can use that environment, and each run that does waits for approval. Set them from a normal terminal, not through an agent. Each command reads its value from a file or asks for it, so none ends up in your shell's history.

### The signing certificate

You need a **Developer ID Application** certificate of the team in `release.json`, with its private key. If you have none, make one in Xcode, under Settings, Accounts, Manage Certificates.

1. In Keychain Access, choose the **login** keychain and **My Certificates**, and find **Developer ID Application**. It must open to show a private key.
2. Right-click the certificate, choose **Export**, and save it as a **Personal Information Exchange (.p12)** with a new, long password.
3. Put both in GitHub. The second command asks for the password:

   ```sh
   base64 -i ~/Downloads/mozaic-signing.p12 | gh secret set MACOS_CERTIFICATE_P12 --env release --repo threeringsdev/mozaic
   gh secret set MACOS_CERTIFICATE_PASSWORD --env release --repo threeringsdev/mozaic
   ```

### The notary key

1. In [App Store Connect](https://appstoreconnect.apple.com/access/integrations/api), under **Users and Access**, **Integrations**, **App Store Connect API**, choose **Team Keys** and generate one with **Developer** access. It has to be a team key: only those have an issuer ID.
2. Note the **Issuer ID** and the **Key ID**, and download the key. Apple lets you download it only once.
3. Check that it works. An empty history means it does; if Apple refuses it, make the key again with **App Manager** access:

   ```sh
   xcrun notarytool history --key ~/Downloads/AuthKey_<Key ID>.p8 --key-id <Key ID> --issuer <Issuer ID>
   ```

4. Put it in GitHub. The last two commands ask for the IDs:

   ```sh
   gh secret set APPLE_API_KEY_P8 --env release --repo threeringsdev/mozaic < ~/Downloads/AuthKey_<Key ID>.p8
   gh secret set APPLE_API_KEY_ID --env release --repo threeringsdev/mozaic
   gh secret set APPLE_API_ISSUER --env release --repo threeringsdev/mozaic
   ```

`gh secret list --env release --repo threeringsdev/mozaic` then lists all five names. Keep the files and the password in your password manager, and delete the files from your Mac.

If the notary key leaks, revoke it in App Store Connect and make a new one. Revoke the certificate only for a real leak: Apple says apps signed with a revoked one can't be installed, and may no longer open where they already are. Apps signed before a certificate expires keep working.

## Check by hand on the first release candidate

Publish `v0.2.0-rc.1` and install it on a Mac that has never run Mozaic.

1. Notarization accepts the DMG's signature timestamp and every program in the app.
2. The DMG opens with no warning, offline too.
3. Terminals, Claude, `mozaic_run_script`, and `osascript` from a terminal work under the hardened runtime.
4. `releases/latest` ignores it.

## Check by hand on the first two with the updater

Publish two release candidates and update from one to the other on that Mac.

1. With **Versions** set to prerelease in Settings → Updates, Mozaic finds the second.
2. It installs when you quit Mozaic and open it again: the window closes and opens by itself. It also closes with a dialog open.
3. macOS doesn't ask about App Management when the helper swaps the app. If it does, write down what it says and what happens after **Don't Allow**.
4. After the update, macOS's questions about folders name Mozaic, not `mozaic-update`, and earlier answers still hold.
5. Terminals opened before the update still work after it.
