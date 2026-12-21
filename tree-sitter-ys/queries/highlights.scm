; Highlights for YS (Neovim names; Zed reads the same file). Later patterns
; win where two match one node, so the general ones come first. Helix, where
; the first match wins, has its own copy in helix/highlights.scm.

(comment) @comment
(tag) @keyword.directive

; ---- code ----
(symbol) @variable
(number) @number
(string) @string
(regex) @string.regexp
(keyword) @string.special.symbol
(block_scalar) @string

((symbol) @operator
  (#match? @operator "^[-+*/<>=!&|%~^]+$"))

((symbol) @constant.builtin
  (#any-of? @constant.builtin "nil" "true" "false"))

((symbol) @variable.builtin
  (#any-of? @variable.builtin "S" "_" "%" "%1" "%2" "%3" "env" "in"))

((symbol) @constant
  (#match? @constant "^[A-Z][A-Z0-9_-]+$"))

(call function: (symbol) @function.call)
(call function: (member field: (symbol) @function.method.call))
(method name: (symbol) @function.method.call)
(member field: (symbol) @property)
(member field: (number) @number)

; The first word of a key or a call that is a special form.
((symbol) @keyword
  (#any-of? @keyword
    "defn" "defn-" "defmacro" "def" "fn" "if" "if-not" "if-let" "when" "when-not" "when-let"
    "cond" "condp" "case" "else" "let" "loop" "recur" "for" "doseq" "dotimes" "each" "while"
    "do" "try" "catch" "finally" "throw" "=>" "and" "or" "not" "->" "->>" "some->" "cond->"
    "as->" "require" "ns" "use"))

; defn name(args): the name is a function.
(key
  .
  (symbol) @_def
  .
  (call function: (symbol) @function)
  (#any-of? @_def "defn" "defn-" "defmacro"))

; name =: value
(pair
  key: (key (symbol) @variable)
  separator: [(assign_sep) (assign_data_sep)])

; ---- data ----
(plain_scalar) @string
(flow_plain) @string
(data_pair key: (plain_scalar) @property)
(data_pair key: (string) @property)
(flow_pair key: (flow_plain) @property)
(flow_pair key: (string) @property)

; ---- punctuation ----
[(code_sep) (data_sep) (assign_sep) (assign_data_sep)] @punctuation.delimiter
["(" ")" "[" "]" "{" "}" "\\("] @punctuation.bracket
"." @punctuation.delimiter
