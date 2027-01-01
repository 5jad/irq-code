# Editor support

`irq lsp` is a Language Server Protocol server on stdin/stdout. It provides:

- diagnostics while you type (all parse errors at once, then type errors), with
  exact statement ranges;
- whole-document formatting (`irq fmt` semantics: comments are kept);
- go to definition and hover for functions, structs, enums and enum variants.

A file listed in the `sources` of an `irq.toml` is checked with the project's other
modules (the editor's unsaved buffers first, then the files on disk), so `use geo` and
`geo.area(...)` resolve, go to definition opens `geo.irq`, and changing a module
re-checks the open files that use it. A file of an irq-web app is checked with the
whole app.

## Helix (`languages.toml`)

```toml
[language-server.irq]
command = "irq"
args = ["lsp"]

[[language]]
name = "irq"
scope = "source.irq"
file-types = ["irq"]
comment-token = "#"
indent = { tab-width = 2, unit = "  " }
language-servers = ["irq"]
```

## Neovim (0.10+)

```lua
vim.filetype.add({ extension = { irq = "irq" } })
vim.api.nvim_create_autocmd("FileType", {
  pattern = "irq",
  callback = function()
    vim.lsp.start({ name = "irq", cmd = { "irq", "lsp" } })
  end,
})
```

## VS Code

The extension is in [`editors/vscode`](../editors/vscode). It highlights `.irq` files and
starts `irq lsp`, which gives diagnostics, formatting, go to definition and hover. It is
not on the Marketplace yet, so build it and install the `.vsix`:

```console
$ cd editors/vscode && npm ci && npx @vscode/vsce package
$ code --install-extension irq-1.0.0-rc.1.vsix
```

Set `irq.path` if `irq` is not on your `PATH`. `npm test` checks the grammar with VS
Code's own tokenizer, against every `.irq` file in the repository.

## Constrained decoding

For model output, `docs/llm/irq.gbnf` is a GBNF grammar (llama.cpp format) that
accepts every program the compiler accepts.
