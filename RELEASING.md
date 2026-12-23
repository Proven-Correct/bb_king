# Releasing

A release goes to PyPI (`bb-code-king`: six wheels and the source distribution) and to crates.io (the crate `bb_king`). Neither lets a version be replaced.

## Each release

1. Raise `version` in `Cargo.toml` (the wheel takes it from there), and run `cargo check` in the root and `cargo +nightly check` in `fuzz/` to update both lock files.
2. Run `scripts/check.sh`, and merge with CI green.
3. Start the *Wheels* workflow by hand if the build or its dependencies changed. It publishes nothing.
4. Tag the commit on `main` and push the tag. The *Release* workflow does the rest.

```sh
git tag -a v<version> -m "bb_king <version>"
git push origin v<version>
```

## Before the first release

- On PyPI, add a *pending publisher*: project `bb-code-king`, owner `Proven-Correct`, repository `bb_king`, workflow `release.yml`, environment `pypi`.
- Publish the crate once by hand with `cargo publish -p bb_king --locked`, before pushing the tag. The workflow skips a version that is already there.
- On crates.io, then add a trusted publisher to the crate, with the same repository and workflow and the environment `crates-io`.
