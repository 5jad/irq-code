# Editor support

`irq lsp` is a Language Server Protocol server on stdin/stdout. It provides:

- diagnostics while you type (all parse errors at once, then type errors), with
  exact statement ranges;
- whole-document formatting (`irq fmt` semantics: comments are kept);
- go to definition and hover for functions, structs, enums and enum variants.

It analyses one file at a time; for multi-module projects run
`irq check-project <dir>` as well.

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

Use any generic LSP client extension and point it at the command `irq lsp` for
`*.irq` files. A dedicated extension is not published yet.

## Constrained decoding

For model output, `docs/llm/irq.gbnf` is a GBNF grammar (llama.cpp format) that
accepts every program the compiler accepts.
