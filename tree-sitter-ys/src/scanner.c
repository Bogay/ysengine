// The YAML layout of YS for tree-sitter: indentation (as Python's grammar
// does it: zero-width NEWLINE, INDENT and DEDENT tokens, with comment lines
// looked past), the ":", "::", "=:" and "=::" separators (only before a
// space, a line end or the end of the file, so `:key` and `a::b` stay
// code), the "- " of a sequence item and block scalars (| and >).
#include "tree_sitter/parser.h"
#include <stdint.h>
#include <string.h>

enum TokenType {
  NEWLINE, INDENT, DEDENT, CODE_SEP, DATA_SEP, ASSIGN_SEP, ASSIGN_DATA_SEP,
  DASH, DASH_EMPTY, BLOCK_SCALAR, ERROR_SENTINEL,
};

#define MAX_DEPTH 256

typedef struct {
  uint16_t indents[MAX_DEPTH];
  uint32_t depth;
} Scanner;

static inline void skip(TSLexer *l) { l->advance(l, true); }
static inline void adv(TSLexer *l) { l->advance(l, false); }
static inline bool is_end(int32_t c) { return c == ' ' || c == '\t' || c == '\r' || c == '\n' || c == 0; }
static inline uint16_t top(Scanner *s) { return s->depth ? s->indents[s->depth - 1] : 0; }

void *tree_sitter_ys_external_scanner_create(void) {
  Scanner *s = calloc(1, sizeof(Scanner));
  return s;
}

void tree_sitter_ys_external_scanner_destroy(void *p) { free(p); }

unsigned tree_sitter_ys_external_scanner_serialize(void *p, char *buf) {
  Scanner *s = p;
  uint32_t n = s->depth * sizeof(uint16_t);
  if (n > TREE_SITTER_SERIALIZATION_BUFFER_SIZE) n = TREE_SITTER_SERIALIZATION_BUFFER_SIZE / sizeof(uint16_t) * sizeof(uint16_t);
  memcpy(buf, s->indents, n);
  return n;
}

void tree_sitter_ys_external_scanner_deserialize(void *p, const char *buf, unsigned n) {
  Scanner *s = p;
  s->depth = 0;
  if (n) {
    memcpy(s->indents, buf, n);
    s->depth = n / sizeof(uint16_t);
  }
}

// A block scalar: its header (| or >, then chomping and indent marks) and
// every following line that is blank or indented past the current block.
static bool block_scalar(Scanner *s, TSLexer *l) {
  adv(l);
  while (l->lookahead == '-' || l->lookahead == '+' || (l->lookahead >= '0' && l->lookahead <= '9')) adv(l);
  while (l->lookahead == ' ' || l->lookahead == '\t') adv(l);
  if (l->lookahead == '#') while (l->lookahead && l->lookahead != '\n') adv(l);
  if (l->lookahead != '\n' && !l->eof(l)) return false;
  l->mark_end(l);
  uint16_t cur = top(s);
  while (l->lookahead == '\n') {
    adv(l);
    uint16_t indent = 0;
    while (l->lookahead == ' ') { indent++; adv(l); }
    if (l->lookahead == '\n' || l->lookahead == '\r') continue;
    if (l->eof(l) || indent <= cur) break;
    while (l->lookahead && l->lookahead != '\n') adv(l);
    l->mark_end(l);
  }
  l->result_symbol = BLOCK_SCALAR;
  return true;
}

// "- ": with content on the same line its column opens a block (so the
// keys of `- a: 1` / `  b: 2` line up in it, as in YAML) that a DEDENT
// closes; with none, the item's content is an indented block below.
static bool dash(Scanner *s, TSLexer *l, const bool *valid) {
  adv(l);
  if (!is_end(l->lookahead) && !l->eof(l)) return false;
  l->mark_end(l);
  while (l->lookahead == ' ' || l->lookahead == '\t') adv(l);
  if (l->lookahead == '\n' || l->lookahead == '\r' || l->lookahead == '#' || l->eof(l)) {
    if (!valid[DASH_EMPTY]) return false;
    l->result_symbol = DASH_EMPTY;
    return true;
  }
  if (!valid[DASH] || s->depth >= MAX_DEPTH) return false;
  s->indents[s->depth++] = (uint16_t)l->get_column(l);
  l->result_symbol = DASH;
  return true;
}

bool tree_sitter_ys_external_scanner_scan(void *p, TSLexer *l, const bool *valid) {
  Scanner *s = p;
  bool error = valid[ERROR_SENTINEL];
  l->mark_end(l);
  while (l->lookahead == ' ' || l->lookahead == '\t') skip(l);

  // Separators.
  if (!error && (valid[CODE_SEP] || valid[DATA_SEP] || valid[ASSIGN_SEP] || valid[ASSIGN_DATA_SEP])
      && (l->lookahead == ':' || l->lookahead == '=')) {
    bool assign = false;
    if (l->lookahead == '=') {
      adv(l);
      if (l->lookahead != ':') return false;
      assign = true;
    }
    adv(l);
    bool data = false;
    if (l->lookahead == ':') { adv(l); data = true; }
    if (!is_end(l->lookahead) && !l->eof(l)) return false;
    enum TokenType t = assign ? (data ? ASSIGN_DATA_SEP : ASSIGN_SEP) : (data ? DATA_SEP : CODE_SEP);
    if (!valid[t]) return false;
    l->mark_end(l);
    l->result_symbol = t;
    return true;
  }

  if (!error && (valid[DASH] || valid[DASH_EMPTY]) && l->lookahead == '-') return dash(s, l, valid);

  if (!error && valid[BLOCK_SCALAR] && (l->lookahead == '|' || l->lookahead == '>')) return block_scalar(s, l);

  bool eol = false;
  uint32_t indent = 0;
  int32_t first_comment = -1;
  for (;;) {
    if (l->lookahead == '\n') { eol = true; indent = 0; skip(l); }
    else if (l->lookahead == ' ') { indent++; skip(l); }
    else if (l->lookahead == '\r' || l->lookahead == '\f') { indent = 0; skip(l); }
    else if (l->lookahead == '\t') { indent += 8; skip(l); }
    else if (l->lookahead == '#') {
      if (!eol) return false;  // a comment after code: the lexer takes it
      if (first_comment == -1) first_comment = (int32_t)indent;
      while (l->lookahead && l->lookahead != '\n') skip(l);
      skip(l);
      indent = 0;
    } else if (l->eof(l)) { indent = 0; eol = true; break; }
    else break;
  }
  if (!eol) return false;
  uint16_t cur = top(s);
  if (valid[INDENT] && indent > cur && s->depth < MAX_DEPTH) {
    s->indents[s->depth++] = (uint16_t)indent;
    l->result_symbol = INDENT;
    return true;
  }
  if ((valid[DEDENT] || !valid[NEWLINE]) && indent < cur && first_comment < (int32_t)cur && s->depth) {
    s->depth--;
    l->result_symbol = DEDENT;
    return true;
  }
  if (valid[NEWLINE] && !error) {
    if (indent > cur && !l->eof(l)) return false;  // the line goes on
    l->result_symbol = NEWLINE;
    return true;
  }
  // The NEWLINE before it was zero-width, so a "- " at the start of a line
  // is found here, past the line break.
  if (!error && (valid[DASH] || valid[DASH_EMPTY]) && l->lookahead == '-') return dash(s, l, valid);
  return false;
}
