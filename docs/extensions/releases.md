# Keep up with Mozaic's releases

A new version of Mozaic can change something your extension uses. If you say [which versions you work with](reference.md#versions-you-work-with), Mozaic turns your extension off when an update leaves that range, and says why, until you release a version that fits. This page is how to hear about a release before it reaches the people who use your extension.

## Hear about the next one

Released versions of Mozaic are on [the releases page](https://github.com/threeringsdev/mozaic/releases). A release candidate, such as `v0.3.0-rc.1`, comes out some days before the version it leads to, and its notes say which extensions' versions changed.

- On GitHub, choose **Watch**, then **Custom**, then **Releases**. GitHub tells you about release candidates too.
- Or follow the [feed](https://github.com/threeringsdev/mozaic/releases.atom).

## Try your extension on it

1. In **Settings → Updates**, set **Versions** to prerelease. Mozaic then downloads release candidates and installs them as it does any update. **App update**, at the top of the window, goes back to the version you had.
2. Open **Extensions**. If yours is off, its page says which version it found and which ones your range takes.
3. In your extension's folder, run `mozaic lint` and `mozaic test`.
4. Change what you need to, widen the range in `[uses]`, and [attach a release](store.md#attach-a-release). People who have your extension are told there is an update, and it loads again once they have both.

End a range before the next minor version you haven't tried, so an update turns your extension off instead of letting it fail.

## Automate it

Each release has a `manifest.json` that names its version, its commit, the oldest macOS it runs on, and the app's zip with its size and SHA-256:

```sh
gh release download v0.3.0-rc.1 --repo threeringsdev/mozaic --pattern manifest.json
```

A scheduled job in your own repository can look for a new release, then build and test your extension with the source at that commit.
