// Starts `gay-engine lsp` for .ys files (see docs/lsp.md).
const vscode = require('vscode');
const { LanguageClient, TransportKind } = require('vscode-languageclient/node');

let client;

// A client for the binary gayEngine.path names now.
function makeClient() {
  const command = vscode.workspace.getConfiguration('gayEngine').get('path') || 'gay-engine';
  const server = { command, args: ['lsp'], transport: TransportKind.stdio };
  return new LanguageClient('gayEngine', 'GAY Engine', server, {
    documentSelector: [{ scheme: 'file', language: 'ys' }],
  });
}

// Stop the running server and start one from the current settings, so a
// changed gayEngine.path takes effect.
async function restart() {
  if (client) await client.stop().catch(() => {});
  client = makeClient();
  await client.start();
}

function activate(context) {
  context.subscriptions.push(
    vscode.commands.registerCommand('gayEngine.restart', restart),
    vscode.workspace.onDidChangeConfiguration((e) => {
      if (e.affectsConfiguration('gayEngine.path')) restart();
    }),
  );
  client = makeClient();
  return client.start();
}

function deactivate() {
  return client?.stop();
}

module.exports = { activate, deactivate };
