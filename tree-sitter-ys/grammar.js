/**
 * @file A tree-sitter grammar for YS, the YAMLScript that GAY Engine runs
 * (docs/yamlscript.md). It reads the YAML layout (indentation, block and
 * flow collections, block scalars) and, in code mode, YS expressions:
 * calls, dot chains, vectors, maps, infix groups, lambdas and literals.
 * `::` switches a value to data mode, as in YS; `:` in data mode stays data.
 * Indentation, the `:`, `::`, `=:` and `=::` separators, the `- ` of a
 * sequence item and block scalars come from src/scanner.c.
 */

const SYMBOL_START = /[A-Za-z_*+!?<>=&%$|^@~\/-]/;
const SYM = String.raw`[A-Za-z_*+!?<>=&%$|^@~\/-][A-Za-z0-9_*+!?<>=&%$|^@~\/'-]*`;
const SYM_REST = String.raw`[A-Za-z0-9_*+!?<>=&%$|^@~\/'-]+`;

module.exports = grammar({
  name: 'ys',

  externals: $ => [
    $._newline,
    $._indent,
    $._dedent,
    $.code_sep,        // ": "  the value is code
    $.data_sep,        // ":: " the value is data (or code again, inside data)
    $.assign_sep,      // "=: " def or let
    $.assign_data_sep, // "=:: "
    $._dash,           // "- " a sequence item with content on its line (opens a block)
    $._dash_empty,     // "-" at the end of its line
    $.block_scalar,    // | or > and its indented lines
    $._error_sentinel,
  ],

  extras: $ => [/[ \t\r\n\f,]/, $.comment],

  word: $ => $.symbol,

  conflicts: $ => [],

  rules: {
    source_file: $ => seq(
      optional(seq($.tag, $._newline)),
      optional(choice($._block, $.sequence)),
    ),

    tag: _ => token(prec(2, /![A-Za-z0-9:.-]*/)),

    comment: _ => token(prec(-1, /#[^\n]*/)),

    // ---- the layout, in code mode ----
    _block: $ => repeat1(choice($.pair, $.expression_statement)),

    expression_statement: $ => seq(repeat1($._expression), $._newline),

    pair: $ => seq(
      field('key', $.key),
      choice(
        seq(field('separator', choice($.code_sep, $.assign_sep)), $._code_value),
        seq(field('separator', choice($.data_sep, $.assign_data_sep)), $._data_value),
      ),
    ),

    key: $ => repeat1($._expression),

    _code_value: $ => choice(
      seq(field('value', $.expressions), $._newline),
      seq($._indent, field('value', choice($.block, $.sequence)), $._dedent),
      prec.right(1, seq($._newline, field('value', $.sequence))),
      field('value', $.block_scalar),
      prec(-1, $._newline),
    ),

    expressions: $ => repeat1($._expression),

    block: $ => $._block,

    sequence: $ => prec.right(repeat1($.sequence_item)),

    sequence_item: $ => choice(
      seq($._dash, field('value', choice($.block, $.sequence)), $._dedent),
      seq($._dash_empty, choice(seq($._indent, field('value', choice($.block, $.sequence)), $._dedent), $._newline)),
    ),

    // ---- data mode ----
    _data_value: $ => choice(
      seq(field('value', $.data), $._newline),
      seq($._indent, field('value', choice($.data_block, $.data_sequence, $.data_item)), $._dedent),
      prec.right(1, seq($._newline, field('value', $.data_sequence))),
      field('value', $.block_scalar),
      prec(-1, $._newline),
    ),

    data: $ => repeat1($._data_node),

    _data_node: $ => choice($.plain_scalar, $.string, $.flow_sequence, $.flow_mapping, $.tag),

    data_block: $ => repeat1($.data_pair),

    data_pair: $ => seq(
      field('key', choice($.plain_scalar, $.string)),
      choice(
        seq(field('separator', $.code_sep), $._data_value),
        seq(field('separator', $.data_sep), $._code_value),
      ),
    ),

    data_sequence: $ => prec.right(repeat1($.data_sequence_item)),

    data_sequence_item: $ => choice(
      seq($._dash, field('value', choice($.data_item, $.data_block, $.data_sequence)), $._dedent),
      seq($._dash_empty, choice(seq($._indent, field('value', choice($.data_block, $.data_sequence)), $._dedent), $._newline)),
    ),

    // A sequence item's value on its own line: data, or a block scalar.
    data_item: $ => choice(seq($.data, $._newline), $.block_scalar),

    // A plain scalar: to the end of the line, a ": " or a " #".
    plain_scalar: _ => token(prec(-2, /([^\s\[\]{}#,:"'|>!&*`@%-]|[-:][^\s])([^\s:]|:+[^\s:]|[ \t]+[^\s#:])*/)),

    flow_sequence: $ => seq('[', repeat($._flow_node), ']'),
    flow_mapping: $ => seq('{', repeat(choice($.flow_pair, $._flow_node)), '}'),
    flow_pair: $ => choice(
      seq(field('key', $._flow_node), field('separator', $.code_sep), field('value', $._flow_node)),
      seq(field('key', $._flow_node), field('separator', $.data_sep), field('value', $._expression)),
    ),
    _flow_node: $ => choice($.string, $.flow_plain, $.flow_sequence, $.flow_mapping),
    flow_plain: _ => token(prec(-2, /([^\s\[\]{}#,:"']|[:-][^\s,\[\]{}])([^\s,\[\]{}:]|:+[^\s:,\[\]{}]|[ \t]+[^\s,\[\]{}#:])*/)),

    // ---- code mode expressions ----
    _expression: $ => choice(
      $.symbol,
      $.number,
      $.string,
      $.regex,
      $.keyword,
      $.call,
      $.member,
      $.method,
      $.vector,
      $.map,
      $.group,
      $.lambda,
      $.quote,
    ),

    symbol: _ => token(new RegExp(`${SYM}(::${SYM_REST})*`)),
    keyword: _ => token(new RegExp(`:${SYM_REST}`)),
    number: _ => token(prec(1, /-?(0x[0-9a-fA-F]+|\d+(\.\d+)?([eE][+-]?\d+)?|\d+\/\d+)/)),
    string: _ => token(choice(
      seq('"', repeat(choice(/[^"\\]/, /\\(.|\n)/)), '"'),
      seq("'", repeat(choice(/[^']/, "''")), "'"),
    )),
    regex: _ => token(seq('/', /[^\s\/)\]]/, repeat(choice(/[^\/\\\n]/, /\\./)), '/')),

    _callee: $ => choice($.symbol, $.member, $.method, $.call, $.keyword, $.group),

    call: $ => prec(2, seq(field('function', $._callee), token.immediate('('), repeat($._expression), ')')),

    member: $ => prec.left(3, seq(
      field('object', choice($.symbol, $.call, $.member, $.group, $.vector, $.map, $.string)),
      token.immediate('.'),
      field('field', choice(alias($._imm_name, $.symbol), alias($._imm_index, $.number), alias($._imm_string, $.string))),
    )),
    _imm_name: _ => token.immediate(new RegExp(SYM)),
    _imm_index: _ => token.immediate(/-?\d+/),
    _imm_string: _ => token.immediate(/"([^"\\]|\\.)*"/),

    // .name(..) with nothing before the dot (a method on what -> gives it).
    method: $ => prec(1, seq('.', field('name', alias($._imm_name, $.symbol)))),

    vector: $ => seq('[', repeat($._expression), ']'),
    map: $ => seq('{', repeat($._expression), '}'),
    group: $ => seq('(', repeat($._expression), ')'),
    lambda: $ => seq('\\(', repeat($._expression), ')'),
    quote: $ => seq("\\'", $._expression),
  },
});
