**Remote play leaves nothing in the temp folder.** Once a browser had opened the page of
`gay mcp --listen` or of the editor's remote play, stopping `gay` with Ctrl-C left its web export
there, about 30 MB each time. `gay` now keeps the export in memory.
