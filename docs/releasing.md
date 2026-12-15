# Releasing guiro and its SDKs

guiro and the four SDKs share one version (contracts.md §11.5): SDK `X.Y.Z`
talks to guiro `X.Y.Z` and downloads that release's binary. The order is
fixed, because every SDK package embeds the sha256 table of the guiro release.

## 1. guiro

1. `version` in `[workspace.package]` of `Cargo.toml` is `X.Y.Z`; master is
   green (`.github/workflows/ci.yml`). What changed is in
   `docs/release-notes/vX.Y.Z.md`: it opens the text of the GitHub release.
2. Optional dry run: Actions → release → Run workflow on master. It builds
   everything and uploads the release files as an artifact, publishes nothing.
3. `git tag -a vX.Y.Z -m "guiro X.Y.Z" && git push origin vX.Y.Z`.
   `.github/workflows/release.yml` builds six binaries (Linux, Windows, macOS
   × x86_64, arm64), checks their runtime dependencies, runs the conformance
   suite on the Linux binary and publishes the GitHub release:

   | File | For |
   |---|---|
   | `guiro-X.Y.Z-<os>-<arch>.gz` | the SDKs (§11.6) |
   | `guiro-X.Y.Z-<os>-<arch>.tar.gz`, `…-windows-….zip` | people |
   | `guiro-X.Y.Z-linux-<arch>.deb`, `.rpm` | people: `packaging/linux`, made with nfpm |
   | `guiro-X.Y.Z-windows-<arch>-setup.exe` | people: `packaging/windows`, Inno Setup |
   | `guiro-X.Y.Z-macos-<arch>.dmg` | people: `packaging/macos`, a `.pkg` inside |
   | `checksums.json` | sha256 of the unpacked binaries; embedded in SDK packages |
   | `SHA256SUMS` | sha256 of every release file |
   | `guiro-conformance-X.Y.Z.tar.gz` | the conformance suite the SDK CIs run |

   Each installer is installed, used, installed again and (but for macOS)
   removed on its own OS first: `packaging/check.sh`. None is signed, there are
   no certificates. Each file of a release has a build attestation
   (`gh attestation verify`).

   The actions in the workflows are pinned to commits and `aqtinstall` and
   `nfpm` to versions. Before a release, look whether they have newer ones.
   `audit.yml` checks the crates for known vulnerabilities every week.

## 2. SDKs

In each SDK repository (`autoguiro/guiro-py`, `guiro-go`, `guiro-ts`,
`guiro-dotnet`), branch `main`:

1. `GUIRO_VERSION` = `X.Y.Z`, plus the package's own version where it keeps
   one (`guiro/_version.py`, `package.json`). Go only: `go generate ./...`
   and commit `checksums_gen.go` — a Go module is its source.
2. Push; CI (`ci.yml`) downloads the release's binary and conformance suite
   and runs tests, linters and the examples on all three OSes. Wait for green.
3. `git tag vX.Y.Z && git push origin vX.Y.Z`. `release.yml` checks that the
   versions agree and every binary address in `checksums.json` answers, then
   publishes:

   | Repository | Registry | Credentials |
   |---|---|---|
   | guiro-py | PyPI `guiro` | trusted publishing (environment `pypi`) |
   | guiro-ts | npm `@autoguiro/guiro` | trusted publishing with provenance (environment `npm`); the first publish needs the secret `NPM_TOKEN` |
   | guiro-dotnet | NuGet `Guiro`, `Guiro.Xunit` | trusted publishing via `NuGet/login` (environment `nuget`, variable `NUGET_USER`) |
   | guiro-go | Go module proxy | none: the tag is the release |

## One-time registry setup (owner)

- **PyPI:** pypi.org → Account → Publishing → Add a pending publisher:
  project `guiro`, owner `autoguiro`, repository `guiro-py`, workflow
  `release.yml`, environment `pypi`.
- **npm:** the package is scoped, because npm refuses the bare name `guiro` as
  too similar to an existing package. Create the npm organization `autoguiro`,
  then a granular token with read and write access to the `@autoguiro` scope and
  "Bypass two-factor authentication" ticked (without it the publish fails with
  `EOTP`), and save it as the secret `NPM_TOKEN` in `autoguiro/guiro-ts`.
  After the first publish:
  npmjs.com → package `@autoguiro/guiro` → Settings → Trusted publisher → GitHub
  Actions, `autoguiro` / `guiro-ts` / `release.yml` / environment `npm`; then
  delete the secret.
- **NuGet:** nuget.org → account → Trusted Publishing → add a policy:
  owner `autoguiro`, repository `guiro-dotnet`, workflow `release.yml`,
  environment `nuget`. Set the repository **variable** (not a secret: the
  workflow reads `vars.NUGET_USER`) `NUGET_USER` to the
  nuget.org profile name.
- **Go:** nothing.
