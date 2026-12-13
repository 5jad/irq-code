// The IRQ extension: starts `irq lsp` for .irq files. Highlighting comes from
// syntaxes/irq.tmLanguage.json; everything else is the language server's.
const vscode = require("vscode");
const { LanguageClient } = require("vscode-languageclient/node");

let client;

function activate(context) {
  const command = vscode.workspace.getConfiguration("irq").get("path") || "irq";
  client = new LanguageClient(
    "irq",
    "IRQ",
    { command, args: ["lsp"] },
    { documentSelector: [{ scheme: "file", language: "irq" }] }
  );
  client.start().catch((error) => {
    vscode.window.showWarningMessage(
      `IRQ: could not start \`${command} lsp\` (${error.message}). Install irq or set "irq.path".`
    );
  });
  context.subscriptions.push({ dispose: () => client && client.stop() });
}

function deactivate() {
  return client ? client.stop() : undefined;
}

module.exports = { activate, deactivate };
