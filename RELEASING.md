# Releasing

claude-game-bar follows [Semantic Versioning](https://semver.org/): `MAJOR.MINOR.PATCH`.

## The bar

Version 4.0 has no release process yet. How the binary and the mod are built, published and
installed is defined with the installation and distribution work. Until then the workspace version
in `Cargo.toml` stays a 4.0 pre-release, and nothing publishes the binary: the `Rust` workflow only
uploads the release binaries it builds as workflow artifacts.

claude-game-bar 3.x is discontinued; its last release, 3.1.1, remains on npm.

## Game asset packages

Each game's assets are a separate npm package, `@claude-game-bar/<game>`, published from
`packages/<game>/` by `.github/workflows/publish-assets.yml` on a push to `master` whose package
version is not on npm yet, with trusted publishing (OIDC, no token) and provenance. The bar fetches
the version its game manifest (`games/<game>/game.toml`) pins, so a new asset version reaches users
only once a manifest pins it. The steps (bump, publish, pin the integrity) and the one-time setup
of a new package are in [CONTRIBUTING.md, *Asset packages*](CONTRIBUTING.md#asset-packages).
