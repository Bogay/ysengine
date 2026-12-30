; Later patterns win, as in Neovim, Zed and Helix from 25.07. The capture names are Neovim's;
; README.md has the command that renames the few Helix spells its own way.

; ---- names

(symbol) @variable
(qualified_symbol) @variable

((symbol) @constant
  (#match? @constant "^[A-Z][A-Z0-9]*(-[A-Z0-9]+)*$"))

((symbol) @variable.builtin
  (#match? @variable.builtin "^(_[0-9]*|\\$.*)$"))

(member property: (symbol) @property)

(call function: (symbol) @function.call)
(call function: (qualified_symbol) @function.call)
(colon_call function: (symbol) @function.call)

; `assoc: s "x" 1` calls assoc; in `assoc s "x": 1` the first form is the call.
(pair key: (symbol) @function.call)
(pair key: (qualified_symbol) @function.call)
(pair key: (form_list . (symbol) @function.call))
(pair key: (form_list . (qualified_symbol) @function.call))

((symbol) @keyword
  (#any-of? @keyword
    "case" "cond" "condf" "condp" "do" "doseq" "dotimes" "each" "for" "if" "if-let" "if-lets" "if-not"
    "if-some" "let" "loop" "recur" "when" "when-let" "when-lets" "when-not" "when-some" "while"
    "then" "else" "try" "catch" "finally" "throw" "fn" "require" "use" "ns"))
; The same words are plain fields after a dot (`s.then`).
(member property: (symbol) @property)

; ---- definitions

(assignment target: (symbol) @variable)
((assignment target: (symbol) @constant)
  (#match? @constant "^[A-Z][A-Z0-9]*(-[A-Z0-9]+)*$"))

; defshader, defplugin and other macros that define a name.
(pair key: (form_list
  . (symbol) @keyword.function
  . (symbol) @function)
  (#match? @keyword.function "^def"))
(pair key: (form_list
  . (symbol) @keyword.function
  . (call function: (symbol) @function))
  (#match? @keyword.function "^def"))

["defn" "defn-" "defasks" "defasks-" "defkernel" "defkernel-" "defmacro" "fn"] @keyword.function
(function_definition name: (_) @function)
(function name: (symbol) @function)
(parameters (symbol) @variable.parameter)
(parameters (default name: (symbol) @variable.parameter))
(parameters (splat (symbol) @variable.parameter))

["if" "if-not" "when" "when-not" "while"] @keyword

; ---- data

(pair key: (plain_scalar) @property)
(flow_pair key: (plain_scalar) @property)
(plain_scalar) @string
(pair key: (plain_scalar) @property)
(flow_pair key: (plain_scalar) @property)

; ---- literals

(string) @string
(raw_string) @string
(block_scalar_content) @string
(escape_sequence) @string.escape
(character) @character
(regex) @string.regexp
(keyword) @string.special.symbol
(number) @number
(boolean) @boolean
(null) @constant.builtin
(interpolation) @none
(interpolation (symbol) @variable)
(interpolation ["$(" ")" "${" "}"] @punctuation.special)

; ---- the rest

(operator) @operator
(dot_operator) @operator
(splat "*" @operator)
(default "=" @operator)
(header) @keyword.directive
(tag) @type
(anchor) @label
(reference) @label
(comment) @comment
(inline_comment) @comment
(block_scalar_header) @punctuation.special

[":" "::" ":::" ":?" "." "," "-"] @punctuation.delimiter
["(" ")" "[" "]" "{" "}" "\\(" "\\{"] @punctuation.bracket
["@" "\\'"] @operator
