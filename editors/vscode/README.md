# IRQ for Visual Studio Code

Support for `.irq` files:

- **Highlighting.** Keywords, sections (`body:`, `auth:`, `reads:` ...), types, strings,
  numbers and comments.
- **From the language server (`irq lsp`):**
  - diagnostics as you type, with the same codes as `irq check`;
  - formatting (`irq fmt`);
  - go to definition;
  - hover.
- **Editing.** Indentation after a line ending in `:`, and `#` comments with the
  comment command.

## Install

1. Install `irq`, so that `irq lsp` runs from a terminal.
2. Build the extension and install the `.vsix`:

```console
$ cd editors/vscode
$ npm ci
$ npx @vscode/vsce package
$ code --install-extension irq-1.0.0-rc.1.vsix
```

If `irq` is not on your `PATH`, set **IRQ: Path** (`irq.path`) to the program.

## Test

`npm test` checks the grammar with VS Code's own tokenizer (vscode-textmate and
oniguruma):

- chosen lines get the right scopes;
- no line of the repository's `.irq` files leaves a string open.
