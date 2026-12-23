# Releasing

For the maintainer. Every step is started by hand; agents may prepare a
release but not publish one.

All published crates have the same version, that of `[workspace.package]`.
Before 1.0, a breaking change needs a new minor version, and so does a new
minimum Rust version. `cyrs-tck`, `cyrs-testkit`, `cyrs-py`, `cyrs-wasm` and
`xtask` are not on crates.io.

## Steps

1. On `main`, with green CI: `cargo xtask gate`, and `cargo package --workspace`
   to see that every crate builds from its package.
2. Complete `CHANGELOG.md`: what breaks, and what to do about it.
3. Run the **release** workflow, first with `dry_run`. It opens a pull request
   that sets the versions and dates the changelogs. Review and merge it.
4. Run the **publish-crates** workflow, first with `dry_run`. It publishes in
   the order of dependencies. A version can never be published twice.
5. Create a GitHub release with the tag `v<version>` on the merge commit, and
   attach the binaries `cypher`, `cypher-lsp` and `cypher-agent`. This starts
   **sign-release**, which adds signatures, an SBOM and provenance, and
   **python-wheels**, which attaches the wheels.

Needed once: the secret `CARGO_REGISTRY_TOKEN`, with the scopes `publish-new`
and `publish-update`.

## If something fails

- **The version is wrong:** close the pull request, correct the changelog, run
  the workflow again.
- **Publishing stopped half way:** run it again; crates that are published
  already are skipped. If one cannot be published, yank the others with
  `cargo yank --version <version> <crate>` and release the next patch version.
- **Signing failed:** run **sign-release** again for the tag. It replaces what
  is there.
- **The release is bad:** yank every crate and mark the GitHub release as
  yanked. Leave the tag.

## Checking a signature

```sh
cosign verify-blob \
  --certificate <file>.crt --signature <file>.sig \
  --certificate-identity-regexp 'github.com/phall1/cyrs' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  <file>
```
