# Releasing

claude-game-bar follows [Semantic Versioning](https://semver.org/): `MAJOR.MINOR.PATCH`, with a
pre-release after a hyphen. The binary, the plugin and the tag have one and the same version, and
only the owner releases it.

## Once, before the first release

1. **The signing key.** Make it on your own computer, outside the repository:

   ```bash
   cargo xtask release key <new file>
   ```

   The command writes the key into the file and prints its public half. Put the public half into
   `OWNER` in `crates/gamebar/src/install/verify.rs` through a pull request. As long as it is `None`,
   no bar takes any binary for a released one, and the release job signs nothing. Keep a copy of the
   file where only you can read it. Bars that are installed know only this key: after its loss, every
   user has to run a new install script.
2. **The environment.** In the repository's settings, make the environment `release` with yourself as
   the required reviewer and with `v*` as the only tags that may deploy. Put the key into its secret
   `GAMEBAR_SIGNING_KEY`:

   ```bash
   gh secret set GAMEBAR_SIGNING_KEY --env release < <the file>
   ```

3. **The tags.** Add a ruleset for the tags `v*` that lets only you create them and nobody change or
   delete them. The release job stops at a tag that no rule protects.

## Each release

1. A pull request sets the version in `Cargo.toml`, `mod/.claude-plugin/plugin.json`, `VERSION` in
   `mod/hooks/index.ts` and, as `v<version>`, the `ref` in `.claude-plugin/marketplace.json`. A test
   fails when one of them differs. It also moves the changelog's entries under the version.
2. Merge it, and tag the merge commit right away: from the merge on, the marketplace names the tag.

   ```bash
   git tag v<version> <commit> && git push origin v<version>
   ```

3. The `Release` workflow checks the tag, tests and builds every target, and waits. Approve it, and
   it signs the binaries, makes the install scripts and publishes the release.

A version that was published is never replaced: a mistake is corrected by the next version.

claude-game-bar 3.x is discontinued; its last release, 3.1.1, remains on npm.
