((comment) @injection.content
  (#set! injection.language "comment"))

((regex) @injection.content
  (#set! injection.language "regex"))

; defshader-glsl name: |
(pair
  key: (form_list . (symbol) @_macro)
  value: (block_scalar (block_scalar_content) @injection.content)
  (#eq? @_macro "defshader-glsl")
  (#set! injection.language "glsl"))

; glsl: |
(pair
  key: (plain_scalar) @_key
  value: (block_scalar (block_scalar_content) @injection.content)
  (#eq? @_key "glsl")
  (#set! injection.language "glsl"))
