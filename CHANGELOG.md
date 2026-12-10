# Changelog

## [Unreleased]

### Added

- Added the `aw-swe` binary. It currently reports that checking is not
  implemented, produces no verdict, and exits with code 2 for every
  invocation; no checks are run.
- Added the `cargo xtask` internal tooling entry point. With no arguments
  or `--help` it prints usage and exits with code 0; any other input is
  rejected with a diagnostic and usage on stderr and exit code 2. No
  tooling or release suites are implemented yet.
