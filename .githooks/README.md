# Git Hooks

Checked-in Git hooks for `zoning`. Enable them once per clone:

```sh
git config core.hooksPath .githooks
```

## Hooks

- **[`pre-push`](pre-push)** — Lints every Markdown file in the commits being pushed with
  `markdownlint-cli2` (via `npx`). It archives the committed bytes — along with
  [`.markdownlint-cli2.jsonc`](../.markdownlint-cli2.jsonc) and any directory-scoped overrides —
  into a temporary snapshot so the hook judges what is actually leaving your machine, not your
  working tree.
