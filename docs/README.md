# Documentation

To use cyrs:

- [Overview](./overview.md): the layers and what each is for.
- [Choosing a layer](./integration-depth.md), with an example of each.
- [Diagnostics](./diagnostics.md): every code.
- [Coverage](./coverage.md): how much of GQL and Cypher, and how we know.
- [Stability](./stability.md): what may change before 1.0 and after.
- [Tree-sitter grammar](./tree-sitter.md) in Neovim, Helix and VS Code.

To work on it:

- [Development](./development.md): build, test, fuzz, measure, CI.
- [Releasing](./release-playbook.md).

[`specs/`](./specs) holds the design decisions. A spec that was accepted is
not edited when things change; a later one amends it. Read
[0006](./specs/0006-one-pipeline.md) first: it says what of the others no
longer holds.

| Spec | About |
| --- | --- |
| [0001](./specs/0001-cypher-frontend.md) | architecture, testing |
| [0002](./specs/0002-schema-file-format.md) | `schema.toml` |
| [0003](./specs/0003-project-manifest.md) | `cypher-project.toml` |
| [0004](./specs/0004-interop-surfaces.md) | WebAssembly, C, Python, tree-sitter |
| [0005](./specs/0005-one-point-zero.md) | what 1.0 needs |
| [0006](./specs/0006-one-pipeline.md) | amendments to all of these |
