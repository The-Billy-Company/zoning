# Changelog Fragments

Per-change release notes for `zoning`. Fragments live here until release, when
[Towncrier](../towncrier.toml) folds them into [`CHANGELOG.md`](../CHANGELOG.md) so pull requests
never conflict over a shared changelog file.

```sh
towncrier create +<slug>.<type>.md   # create a fragment in the same PR as your change
towncrier build --version x.y.z      # assemble CHANGELOG.md at release time
```

## When to Write One

Add a `+<slug>.<type>.md` fragment in the same PR for any user-visible, CLI, behavior,
performance, or security change. Skip only for comment-only, formatting-only, or pure-internal
refactors with zero observable effect — when in doubt, write the fragment.

## Fragment Types

Valid `<type>` values are `note`, `added`, `changed`, `deprecated`, `removed`, `fixed`, and
`security`:

- **`note`** is the release's opening lede rather than a bullet — rendered above every category.
  Use it at most once per release for prose someone should read before the list of changes.
- **Formatting & publishing**: Multi-paragraph Markdown and fenced code are preserved (`wrap = false`
  in [`towncrier.toml`](../towncrier.toml)), and everything assembled here becomes the GitHub
  Release body verbatim on tag.
- **Strict filenames**: Only `.gitkeep` and `README.md` are ignored, so a typoed fragment name
  fails the release build instead of disappearing silently.
