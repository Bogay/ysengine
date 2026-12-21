; Highlights for YS in Helix: the first matching pattern wins, so the specific
; ones come first (the same patterns as ../highlights.scm, in the other order).

; ---- punctuation ----
[(code_sep) (data_sep) (assign_sep) (assign_data_sep)] @punctuation.delimiter

(flow_pair key: (string) @variable.other.member)

(flow_pair key: (flow_plain) @variable.other.member)

(data_pair key: (string) @variable.other.member)

(data_pair key: (plain_scalar) @variable.other.member)

(flow_plain) @string

; ---- data ----
(plain_scalar) @string

; name =: value
(pair
  key: (key (symbol) @variable)
  separator: [(assign_sep) (assign_data_sep)])

; defn name(args): the name is a function.
(key
  .
  (symbol) @_def
  .
  (call function: (symbol) @function)
  (#any-of? @_def "defn" "defn-" "defmacro"))

; The first word of a key or a call that is a special form.
((symbol) @keyword
  (#any-of? @keyword
    "defn" "defn-" "defmacro" "def" "fn" "if" "if-not" "if-let" "when" "when-not" "when-let"
    "cond" "condp" "case" "else" "let" "loop" "recur" "for" "doseq" "dotimes" "each" "while"
    "do" "try" "catch" "finally" "throw" "=>" "and" "or" "not" "->" "->>" "some->" "cond->"
    "as->" "require" "ns" "use"))

(member field: (number) @constant.numeric)

(member field: (symbol) @variable.other.member)

(method name: (symbol) @function.method)

(call function: (member field: (symbol) @function.method))

(call function: (symbol) @function)

((symbol) @constant
  (#match? @constant "^[A-Z][A-Z0-9_-]+$"))

((symbol) @variable.builtin
  (#any-of? @variable.builtin "S" "_" "%" "%1" "%2" "%3" "env" "in"))

((symbol) @constant.builtin
  (#any-of? @constant.builtin "nil" "true" "false"))

((symbol) @operator
  (#match? @operator "^[-+*/<>=!&|%~^]+$"))

(block_scalar) @string

(keyword) @string.special.symbol

(regex) @string.regexp

(string) @string

(number) @constant.numeric

; ---- code ----
(symbol) @variable

(tag) @keyword.directive

(comment) @comment
