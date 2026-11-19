// Starts `gay-engine lsp` for .ys files (see docs/lsp.md).
const vscode = require('vscode');
const { LanguageClient, TransportKind } = require('vscode-languageclient/node');

let client;

function activate(context) {
  const command = vscode.workspace.getConfiguration('gayEngine').get('path') || 'gay-engine';
  const server = { command, args: ['lsp'], transport: TransportKind.stdio };
  client = new LanguageClient('gayEngine', 'GAY Engine', server, {
    documentSelector: [{ scheme: 'file', language: 'ys' }],
  });
  context.subscriptions.push(
    vscode.commands.registerCommand('gayEngine.restart', () => client.restart()),
  );
  return client.start();
}

function deactivate() {
  return client?.stop();
}

module.exports = { activate, deactivate };
