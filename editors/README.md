# Editor Adapters

Language integrations that teach editors `.zone` syntax and connect them to `zoning lsp --stdio`
for diagnostics, hover, completion, navigation, formatting, rename, and code actions.

None of these adapters bundle the `zoning` executable — install it separately on your editor's
`PATH` (or install and manage integrations with `zone setup`).

| Folder | Editor & Contents |
| --- | --- |
| [`vscode/`](vscode/README.md) | Cursor and VS Code extension: TextMate grammar, language config, LSP client, and setup/status commands |
| [`zed/`](zed/README.md) | Zed extension: Tree-sitter grammar, highlight/outline/indent queries, LSP launcher, and upstream registry templates |
| [`vim/`](vim/README.md) | Shared Vim and Neovim runtime package: `package`/`workspace`-guarded `.zone` detection (leaving BIND DNS files alone), syntax/indent/folding, Neovim 0.11 native LSP, legacy LSP adapters, and terminal icons |
| [`neovim/`](neovim/README.md) | Symlink-free Neovim compatibility note pointing to the canonical [`vim/`](vim/README.md) package |
