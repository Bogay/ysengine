**A script drives a real browser.** The new [webdriver](docs/plugins/webdriver.md) package for
`gay script` starts Chrome through `chromedriver`, opens a page, runs JavaScript in it, presses
keys, clicks, takes its picture and reads its console (`wd-start`, `wd-go`, `wd-js`, `wd-wait`,
`wd-press`, `wd-shot`, `wd-errors`, ..). With `remote-listen` one script tests a game's browser
build. Scripts also get `write-bytes(path base64)` and `at-exit(ask)`, an ask done when the script
ends, however it ends.
