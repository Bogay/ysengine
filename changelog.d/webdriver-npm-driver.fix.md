**A script's browser stops its driver.** `wd/close` (and a script that ends early) left
`chromedriver` running when it came from npm, whose `chromedriver` is a small program that starts
the real one ([docs/plugins/webdriver.md](docs/plugins/webdriver.md)).
