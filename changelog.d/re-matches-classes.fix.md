**`re-matches` with `\S`, `\W` or `\D` in a class.** `re-matches(/([\s\S]*)/ text)` gave `nil` where
`re-find` found a match. It now reads the pattern the same way.
