**Components in the html package.** A `+card(title="{{b.title}}"):` key calls a function of its props
and children that returns a tree, from `"components"` in the options of `html-string` and
`html-render`. `html-shadow` puts the same component in a declarative shadow root, without
JavaScript. The template package has `{{#call name}}` for functions of your own
([docs/plugins/html.md](docs/plugins/html.md#components)).
