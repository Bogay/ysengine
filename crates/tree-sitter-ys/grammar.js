/**
 * @file Tree-sitter grammar for YS (YAMLScript 0.3.7, as GAY Engine's crates/gay-ys-front reads it)
 * @license MIT
 */

/// <reference types="tree-sitter-cli/dsl" />
// @ts-check

// YS is YAML whose plain scalars are expressions (code mode) or text (data
// mode). `key::` and a `!` tag switch between the two, so the mode is part of
// the grammar: `_code_*` and `_data_*` rules. src/scanner.c reads what needs
// lookahead: indentation, which line starts a mapping, the `:` that ends a
// key, block scalars and plain text.

const WORD = '[a-zA-Z_][a-zA-Z0-9_]*(?:-[a-zA-Z0-9_]+)*';
const INT = '[-+]?[0-9]+';
const FLOAT = `${INT}\\.[0-9]+(?:[eE]${INT})?`;

const OPERATORS = [
  '=>', '//', '**', '==', '!=', '<=', '>=', '%', '%%', '&&', '||', '&&&', '|||', '=~', '!~', '=~~', '!~~',
  '..', '...', '-', '+', '*', '/', '<', '>', '&',
];

/** `a op b op c`, else a plain run of forms. Whole contents only, as `yes_expr` reads it. */
const contents = $ => choice($.infix, repeat1($._item));

module.exports = grammar({
  name: 'ys',

  // `,` is whitespace in YS code but separates items in data, so it is not here.
  extras: $ => [/\s/, $.comment, $.inline_comment],

  externals: $ => [
    $._code_mapping_start,
    $._data_mapping_start,
    $._sequence_start,
    $._block_end,
    $._separator, // between two entries of a block
    $._dash,
    $._colon, // ':' that ends a key
    $._double_colon, // '::', the value is in the other mode
    $._triple_colon,
    $._conditional_colon, // ':?' and ':??' (data mode)
    $._code_key_start, // before a key that is code, in data mode
    $._text_key_start, // and before any other
    $._plain_start, // before a value that is plain text
    $._plain, // plain text in a data block
    $._flow_plain, // and inside [ ] or { }
    $._number,
    $._boolean,
    $._null,
    $._block_scalar_header,
    $.block_scalar_content,
    $._interpolation_start, // '$(' whose ')' is in the same string
    $._document_start, // '---' at the start of a line
    $._error_sentinel,
  ],

  word: $ => $.symbol,

  conflicts: $ => [
    [$.infix, $._item],
    [$._flow_code, $.infix],
  ],

  rules: {
    source_file: $ => choice(
      seq(optional($._document), repeat(seq(alias($._document_start, '---'), optional($._document)))),
    ),

    _document: $ => choice(
      seq(alias(choice('!ys-0', '!ys', '!code', '!YS-v0', '!yamlscript/v0', '!yamlscript/v0/code'), $.header), optional($._code_value)),
      seq(alias(choice(
        '!ys-0:', '!ys:', '!data', '!YS-v0:', '!yamlscript/v0:', '!yamlscript/v0/data',
        '!yaml', '!bare', '!yamlscript/v0/bare',
      ), $.header), optional($._data_value)),
      // The engine's prelude and plugin files have no header: they are code.
      $._code_value,
    ),

    comment: _ => token(/#[^\n]*/),
    inline_comment: _ => token(/\\"(\\.|[^\\"])*"/),

    // ------------------------------------------------------------- code mode

    _code_value: $ => choice(
      $._expression,
      alias($.code_mapping, $.mapping),
      $.block_scalar,
      seq(alias($._code_tag, $.tag), optional($._code_value)),
      seq(alias($._switch_tag, $.tag), optional($._data_value)),
      seq($.anchor, $._code_value),
    ),

    code_mapping: $ => seq(
      $._code_mapping_start,
      $._code_entry,
      repeat(seq($._separator, $._code_entry)),
      $._block_end,
    ),

    _code_entry: $ => choice(
      $.function_definition,
      $.function,
      $.assignment,
      alias($.code_pair, $.pair),
      alias($.data_block, $.pair),
    ),

    // `::` alone: data, most often a function's doc string.
    data_block: $ => seq(alias($._double_colon, '::'), field('value', optional($._data_value))),

    // What follows a code key: `:` keeps code mode, `::` switches to data.
    _code_body: $ => choice(
      seq(alias($._colon, ':'), field('value', optional($._code_value))),
      seq(alias($._double_colon, '::'), field('value', optional($._data_value))),
      seq(alias($._triple_colon, ':::'), field('value', optional($._data_value))),
    ),

    function_definition: $ => seq(
      choice('defn', 'defn-', 'defasks', 'defasks-', 'defkernel', 'defkernel-', 'defmacro'),
      field('name', choice($.symbol, $.qualified_symbol)),
      optional(field('parameters', choice($.parameters, $.vector))),
      $._code_body,
    ),

    function: $ => seq(
      'fn',
      optional(field('name', $.symbol)),
      optional(field('parameters', $.parameters)),
      $._code_body,
    ),

    parameters: $ => seq(token.immediate('('), repeat($._item), ')'),

    assignment: $ => seq(
      field('target', choice($._form, $.form_list)), // a list: `a b =: pair`
      field('operator', alias(
        choice('=', '+=', '-=', '*=', '/=', '||=', '|||=', '**=', '.='),
        $.operator,
      )),
      $._code_body,
    ),

    code_pair: $ => seq(field('key', choice($.conditional_key, $._expression)), $._code_body),

    // These read everything after their name as one test: `if a == b:`.
    conditional_key: $ => prec.dynamic(2, seq(
      field('keyword', choice('if', 'if-not', 'when', 'when-not', 'while')),
      field('condition', $._expression),
    )),

    _expression: $ => choice(
      $._form,
      $.operator,
      $.infix,
      $.form_list,
    ),

    // `assoc s "x" 1`: a call or its arguments, spelled without parentheses.
    form_list: $ => prec.dynamic(-1, seq($._item, repeat1($._item))),

    infix: $ => prec.dynamic(1, seq($._form, repeat1(seq($.operator, $._form)))),

    _item: $ => choice($._form, $.operator, ','),

    operator: _ => choice(...OPERATORS, '|'),

    _form: $ => choice(
      $._atom,
      $.call,
      $.member,
      alias($.leading_member, $.member),
      $.colon_call,
      $.splat,
      $.default,
    ),

    _atom: $ => choice(
      $.symbol,
      $.qualified_symbol,
      $.keyword,
      $.number,
      $.boolean,
      $.null,
      $.string,
      $.raw_string,
      $.regex,
      $.character,
      $.reference,
      $.group,
      $.vector,
      $.map,
      $.set,
      $.short_function,
      $.quote,
      $.deref,
    ),

    call: $ => prec(3, seq(
      field('function', choice($.symbol, $.qualified_symbol)),
      field('arguments', $.arguments),
    )),

    arguments: $ => seq(token.immediate('('), optional(contents($)), ')'),

    member: $ => prec.left(2, seq(
      field('object', $._form),
      choice(
        seq('.', field('property', choice(
          $.call,
          $.symbol,
          $.qualified_symbol,
          alias($._index, $.number),
          $.string,
          $.raw_string,
          $.vector,
          $.map,
          $.regex,
          $.short_function,
          $.group,
        ))),
        field('property', $.dot_operator),
      ),
    )),

    // `.f(x)` with nothing before it, as in `cycle(s): .drop(3)`.
    leading_member: $ => prec(1, seq('.', field('property', choice($.call, $.symbol)))),

    _index: _ => token.immediate(/-?[0-9]+/),

    // `x.?` (truey?), `x.#` (count), `x.$` (last) and the others.
    dot_operator: _ => token.immediate(/\.(\?\??|!!?|\+\+|--|#|@|\$|>>>|>)/),

    // `x:f` is `f(x)`.
    colon_call: $ => prec.left(2, seq(
      field('argument', $._form),
      token.immediate(prec(1, /\.?:/)),
      field('function', alias(token.immediate(new RegExp(`~?(?:${WORD}(?:::${WORD})*/)?${WORD}[+?!]?`)), $.symbol)),
    )),

    splat: $ => prec.left(2, seq($._form, token.immediate('*'))),

    // `name=value` in a parameter list.
    default: $ => prec.right(1, seq(
      field('name', $.symbol),
      token.immediate('='),
      field('value', $._form),
    )),

    group: $ => seq('(', optional(contents($)), ')'),
    vector: $ => seq('[', repeat($._item), ']'),
    map: $ => seq('{', repeat($._item), '}'),
    set: $ => seq('\\{', repeat($._item), '}'),
    short_function: $ => seq('\\(', optional(contents($)), ')'),
    quote: $ => seq('\\\'', $._form),
    deref: $ => prec(4, seq('@', $._atom)),

    // `$NAME` and `$$$NAME` are ast-grep's metavariables; YS itself uses `$x`
    // for the stream variables.
    symbol: _ => token(choice(
      new RegExp(`[~]?${WORD}[+?!]?`),
      new RegExp(`\\$+(?:${WORD})?`),
      '->', '->>',
      '$#',
    )),

    qualified_symbol: _ => token(choice(
      new RegExp(`${WORD}(?:::${WORD})+`),
      new RegExp(`${WORD}(?:(?:::|\\.)${WORD})*/${WORD}[+?!]?`),
    )),

    keyword: _ => token(new RegExp(`:${WORD}\\??`)),

    reference: _ => token(/\*\*?[.:$^~a-zA-Z][^\s,\]})(]*/),

    number: _ => token(choice(
      new RegExp(INT + '[NM]?'),
      new RegExp(FLOAT + 'M?'),
      /[-+]?0x[0-9a-fA-F]+/,
      /[-+]?0o[0-7]+/,
      /[-+]?[0-9]+\/[0-9]+/,
      /[-+]?[0-9]+r[0-9a-zA-Z]+/,
      /\\\\(Inf|-Inf|NaN)/,
    )),

    boolean: _ => choice('true', 'false'),
    null: _ => 'nil',

    character: _ => token(/\\\\(newline|space|tab|formfeed|backspace|return|[^\s])/),

    regex: _ => token(/\/(\\.|[^\\\/\s])(\\.|[^\\\/\n])*\//),

    // A code string, with `$name`, `${name}`, `$name(args)` and `$(expr)` in it.
    string: $ => seq(
      '"',
      repeat(choice(
        alias(token.immediate(prec(1, /[^"\\$]+/)), $.string_content),
        alias(token.immediate('$'), $.string_content),
        $.escape_sequence,
        $.interpolation,
      )),
      token.immediate('"'),
    ),

    escape_sequence: _ => token.immediate(prec(1, /\\(x[0-9a-fA-F]{2}|u[0-9a-fA-F]{4}|U[0-9a-fA-F]{8}|[^xuU])/)),

    interpolation: $ => choice(
      alias(token.immediate(prec(2, /\$[a-zA-Z][a-zA-Z0-9]*(-[a-zA-Z0-9]+)*/)), $.symbol),
      seq(
        token.immediate(prec(2, '${')),
        alias(token.immediate(/[a-zA-Z][a-zA-Z0-9]*(-[a-zA-Z0-9]+)*/), $.symbol),
        token.immediate('}'),
      ),
      seq(alias($._interpolation_start, '$('), optional(contents($)), ')'),
    ),

    raw_string: _ => token(/'([^']|'')*'/),

    // ------------------------------------------------------------- data mode

    _data_value: $ => choice(
      seq($._plain_start, $._plain_text),
      $._quoted,
      alias($.data_mapping, $.mapping),
      $.sequence,
      $.flow_sequence,
      $.flow_mapping,
      $.block_scalar,
      seq(alias($._switch_tag, $.tag), optional($._code_value)),
      seq(alias($._data_tag, $.tag), optional($._data_value)),
      seq($.anchor, $._data_value),
    ),

    _plain_text: $ => choice(
      alias($._plain, $.plain_scalar),
      alias($._number, $.number),
      alias($._boolean, $.boolean),
      alias($._null, $.null),
    ),

    _quoted: $ => choice(
      alias($._data_string, $.string),
      $.raw_string,
      $.reference,
    ),

    _data_string: $ => seq(
      '"',
      repeat(choice(
        alias(token.immediate(prec(1, /[^"\\]+/)), $.string_content),
        $.escape_sequence,
      )),
      token.immediate('"'),
    ),

    data_mapping: $ => seq(
      $._data_mapping_start,
      $._data_entry,
      repeat(seq($._separator, $._data_entry)),
      $._block_end,
    ),

    _data_entry: $ => choice(
      seq($._text_key_start, alias($.data_pair, $.pair)),
      seq($._code_key_start, choice($.assignment, alias($.data_code_pair, $.pair), alias($.code_block, $.pair))),
    ),

    // `:when x:` and `::use: fs`, or `=>:`.
    data_code_pair: $ => seq(
      optional(alias(token(prec(1, /::?/)), $.code_mark)),
      field('key', choice($.conditional_key, $._expression)),
      $._code_body,
    ),

    // `::` alone: code.
    code_block: $ => choice(
      seq(alias($._double_colon, '::'), field('value', optional($._code_value))),
      seq(alias($._triple_colon, ':::'), field('value', optional($._data_value))),
    ),

    data_pair: $ => seq(field('key', choice($._plain_text, $._quoted)), choice(
      seq(alias($._colon, ':'), field('value', optional($._data_value))),
      seq(alias($._double_colon, '::'), field('value', optional($._code_value))),
      seq(alias($._conditional_colon, ':?'), field('value', optional($._code_value))),
      seq(alias($._triple_colon, ':::'), field('value', optional($._data_value))),
    )),

    sequence: $ => seq(
      $._sequence_start,
      $.sequence_item,
      repeat(seq($._separator, $.sequence_item)),
      $._block_end,
    ),

    sequence_item: $ => seq(alias($._dash, '-'), optional($._data_value)),

    flow_sequence: $ => seq('[', commaSep(choice($._flow_value, $.flow_pair)), ']'),
    flow_mapping: $ => seq('{', commaSep(choice($.flow_pair, $._flow_scalar)), '}'),

    flow_pair: $ => seq(field('key', $._flow_scalar), choice(
      seq(alias($._colon, ':'), field('value', optional($._flow_value))),
      seq(alias($._double_colon, '::'), field('value', optional($._flow_code))),
    )),

    _flow_value: $ => choice(
      $._flow_scalar,
      $.flow_sequence,
      $.flow_mapping,
      seq(alias($._switch_tag, $.tag), optional($._flow_code)),
      seq(alias($._data_tag, $.tag), optional($._flow_value)),
    ),

    // Code in flow data stops at the comma, so it can't hold one.
    _flow_code: $ => choice($.infix, repeat1(choice($._form, $.operator))),

    _flow_scalar: $ => choice(
      alias($._flow_plain, $.plain_scalar),
      alias($._number, $.number),
      alias($._boolean, $.boolean),
      alias($._null, $.null),
      $._quoted,
    ),

    // ----------------------------------------------------------- both modes

    // `!`, `!name:`: the value is in the other mode. `!name` calls name.
    _switch_tag: _ => token(/!([^\s,\[\]{}]*:)?/),
    _code_tag: _ => token(/!:?[^\s,\[\]{}:]([^\s,\[\]{}]*[^\s,\[\]{}:])?/),
    _data_tag: _ => token(/!:?[^\s,\[\]{}:]([^\s,\[\]{}]*[^\s,\[\]{}:])?/),
    anchor: _ => token(/&[a-zA-Z][^\s,\[\]{}]*/),

    block_scalar: $ => seq(
      alias($._block_scalar_header, $.block_scalar_header),
      optional($.block_scalar_content),
    ),
  },
});

/** Items separated by commas, a trailing one allowed. */
function commaSep(rule) {
  return optional(seq(rule, repeat(seq(',', rule)), optional(',')));
}
