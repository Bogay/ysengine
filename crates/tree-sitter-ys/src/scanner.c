// The parts of YS that need lookahead or a stack: indentation, which line
// starts a mapping, the ':' that ends a key, YAML plain text and block scalars.
//
// Block tokens are zero-width and come before the line breaks and comments
// that follow an entry, so a comment lands beside the entry it is above.

#include "tree_sitter/array.h"
#include "tree_sitter/parser.h"

#include <string.h>

enum TokenType {
    CODE_MAPPING_START,
    DATA_MAPPING_START,
    SEQUENCE_START,
    BLOCK_END,
    SEPARATOR,
    DASH,
    COLON,
    DOUBLE_COLON,
    TRIPLE_COLON,
    CONDITIONAL_COLON,
    CODE_KEY_START,
    TEXT_KEY_START,
    PLAIN_START,
    PLAIN,
    FLOW_PLAIN,
    NUMBER,
    BOOLEAN,
    NULL_VALUE,
    BLOCK_SCALAR_HEADER,
    BLOCK_SCALAR_CONTENT,
    INTERPOLATION_START,
    DOCUMENT_START,
    ERROR_SENTINEL,
};

typedef struct {
    uint16_t column;
    uint16_t is_sequence;
} Block;

typedef struct {
    Array(Block) blocks;
} Scanner;

static inline void advance(TSLexer *lexer) { lexer->advance(lexer, false); }
static inline void skip(TSLexer *lexer) { lexer->advance(lexer, true); }

static inline bool is_break(int32_t c) { return c == '\n' || c == '\r'; }
static inline bool is_blank(int32_t c) { return c == ' ' || c == '\t'; }
static inline bool is_space(int32_t c) { return is_blank(c) || is_break(c); }
static inline bool ends_token(TSLexer *lexer) { return is_space(lexer->lookahead) || lexer->eof(lexer); }
static inline bool is_flow_mark(int32_t c) { return c == ',' || c == '[' || c == ']' || c == '{' || c == '}'; }

// The column blocks are inside: their entries' column, or -1 at the top.
static int32_t parent_column(const Scanner *s) {
    return s->blocks.size > 0 ? (int32_t)array_back(&s->blocks)->column : -1;
}

static bool in_sequence(const Scanner *s) { return s->blocks.size > 0 && array_back(&s->blocks)->is_sequence; }

// Go to the next text, over spaces, line breaks and comments. Returns whether
// a line break was passed.
static bool skip_to_text(TSLexer *lexer) {
    bool crossed = false;
    for (;;) {
        if (is_break(lexer->lookahead)) {
            crossed = true;
            skip(lexer);
        } else if (is_blank(lexer->lookahead)) {
            skip(lexer);
        } else if (lexer->lookahead == '#') {
            while (!is_break(lexer->lookahead) && !lexer->eof(lexer)) skip(lexer);
        } else {
            return crossed;
        }
    }
}

static bool can_start_plain(int32_t c) { return c >= 128 || (c > 0 && !strchr("\"'[]{},&*!|>#%@`", (char)c)); }

// Is there a key in the rest of the line: text, then ':'s before a space? A
// line that opens with a quote has one only right after the quoted text.
static bool line_has_key(TSLexer *lexer, bool data) {
    int32_t quote = lexer->lookahead;
    if (data && (quote == '[' || quote == '{')) return false;
    if (quote == '"' || quote == '\'') {
        advance(lexer);
        while (lexer->lookahead != quote) {
            if (is_break(lexer->lookahead) || lexer->eof(lexer)) return false;
            if (quote == '"' && lexer->lookahead == '\\') advance(lexer);
            advance(lexer);
        }
        advance(lexer);
        while (is_blank(lexer->lookahead)) advance(lexer);
        if (lexer->lookahead != ':') return false;
    }
    bool after_space = false;
    while (!is_break(lexer->lookahead) && !lexer->eof(lexer)) {
        int32_t c = lexer->lookahead;
        if (c == '#' && after_space) return false;
        after_space = is_blank(c);
        advance(lexer);
        if (c == ':') {
            // data's `key:?` and `key:??`
            if (data) {
                while (lexer->lookahead == '?') advance(lexer);
            }
            if (ends_token(lexer)) return true;
        }
    }
    return false;
}

static bool push_block(Scanner *s, TSLexer *lexer, int32_t column, bool is_sequence, enum TokenType type) {
    // The state must fit tree-sitter's buffer (see serialize).
    if (s->blocks.size >= TREE_SITTER_SERIALIZATION_BUFFER_SIZE / sizeof(Block)) return false;
    Block block = {(uint16_t)column, is_sequence};
    array_push(&s->blocks, block);
    lexer->result_symbol = type;
    return true;
}

// In data mode a key is code when it assigns (`x =:`), has a ':' in front of
// more than a word (`:when x:`, `::use: fs`), or is `=>` or `::` alone.
static void scan_key_kind(TSLexer *lexer) {
    bool colon = lexer->lookahead == ':';
    bool word = true;
    int32_t before = 0, last = 0;
    uint32_t length = 0;
    int32_t first = lexer->lookahead;
    lexer->result_symbol = TEXT_KEY_START;
    if (!colon && !can_start_plain(first)) return;
    while (!is_break(lexer->lookahead) && !lexer->eof(lexer)) {
        int32_t c = lexer->lookahead;
        advance(lexer);
        if (c == ':' && (ends_token(lexer) || (length > 0 && lexer->lookahead == ':'))) break;
        if (length > 0 && !(c == '-' || c == '_' || (c >= '0' && c <= '9') || (c >= 'a' && c <= 'z') ||
                            (c >= 'A' && c <= 'Z'))) {
            word = false;
        }
        before = last;
        last = c;
        length++;
    }
    bool assigns = last == '=' && length > 2 && (before == ' ' || strchr("+-*/.|", (char)before) != NULL);
    bool arrow = length == 2 && first == '=' && last == '>';
    if (assigns || arrow || (colon && !word) || (colon && length <= 1)) lexer->result_symbol = CODE_KEY_START;
}

// '|' or '>' and its indicators, at the end of the line but for a comment.
static bool scan_block_scalar_header(TSLexer *lexer) {
    advance(lexer);
    while (lexer->lookahead == '+' || lexer->lookahead == '-' || (lexer->lookahead >= '1' && lexer->lookahead <= '9')) {
        advance(lexer);
    }
    lexer->mark_end(lexer);
    while (is_blank(lexer->lookahead)) advance(lexer);
    if (!is_break(lexer->lookahead) && lexer->lookahead != '#' && !lexer->eof(lexer)) return false;
    lexer->result_symbol = BLOCK_SCALAR_HEADER;
    return true;
}

// The zero-width block tokens, and the '-' and '---' marks.
static bool scan_block(Scanner *s, TSLexer *lexer, const bool *valid) {
    lexer->mark_end(lexer);
    bool crossed = skip_to_text(lexer);
    bool at_end = lexer->eof(lexer);
    int32_t column = at_end ? -1 : (int32_t)lexer->get_column(lexer);
    int32_t parent = parent_column(s);
    bool recovering = valid[ERROR_SENTINEL];

    // '- ' starts a list entry; '---' at the start of a line, a document.
    int dashes = 0;
    if (lexer->lookahead == '-' && (column == 0 || valid[DASH] || valid[SEQUENCE_START] || in_sequence(s))) {
        while (lexer->lookahead == '-' && dashes < 3) {
            advance(lexer);
            dashes++;
        }
        if (!ends_token(lexer)) dashes = 0;
    }
    bool dash = dashes == 1;
    if (dashes == 3 && column == 0) {
        if (s->blocks.size > 0 && valid[BLOCK_END]) {
            (void)array_pop(&s->blocks);
            lexer->result_symbol = BLOCK_END;
            return true;
        }
        if (!valid[DOCUMENT_START]) return false;
        lexer->mark_end(lexer);
        lexer->result_symbol = DOCUMENT_START;
        return true;
    }
    if (dash && valid[DASH] && !recovering) {
        lexer->mark_end(lexer);
        lexer->result_symbol = DASH;
        return true;
    }
    if (dash && valid[SEQUENCE_START] && !recovering &&
        (column > parent || (column == parent && !in_sequence(s) && crossed))) {
        return push_block(s, lexer, column, true, SEQUENCE_START);
    }

    if (s->blocks.size > 0 && (crossed || at_end)) {
        // `key:` with its list at the key's own column ends where the dashes do.
        bool list_over = column == parent && in_sequence(s) && !dash;
        if (valid[BLOCK_END] && (column < parent || list_over)) {
            (void)array_pop(&s->blocks);
            lexer->result_symbol = BLOCK_END;
            return true;
        }
        if (valid[SEPARATOR] && column == parent) {
            lexer->result_symbol = SEPARATOR;
            return true;
        }
    }

    if (valid[BLOCK_SCALAR_HEADER] && !recovering && (lexer->lookahead == '|' || lexer->lookahead == '>')) {
        return scan_block_scalar_header(lexer);
    }
    if (valid[TEXT_KEY_START] && !recovering) {
        scan_key_kind(lexer);
        return true;
    }
    bool starts_plain = !at_end && column > parent && can_start_plain(lexer->lookahead);

    // A mapping starts on a line of its own, after a dash or at the top.
    bool data = valid[DATA_MAPPING_START];
    if ((valid[CODE_MAPPING_START] || data) && !recovering && !dash && column > parent &&
        (crossed || in_sequence(s) || s->blocks.size == 0) &&
        lexer->lookahead != '!' && lexer->lookahead != '&' && line_has_key(lexer, data)) {
        return push_block(s, lexer, column, false, data ? DATA_MAPPING_START : CODE_MAPPING_START);
    }
    if (valid[PLAIN_START] && !recovering && !dash && starts_plain) {
        lexer->result_symbol = PLAIN_START;
        return true;
    }
    return false;
}

// ':', '::', ':::', ':?' or ':??' before a space (or, in flow, a bracket).
static bool scan_colon(TSLexer *lexer, const bool *valid) {
    int colons = 0;
    while (lexer->lookahead == ':' && colons < 4) {
        advance(lexer);
        colons++;
    }
    enum TokenType type = colons == 1 ? COLON : colons == 2 ? DOUBLE_COLON : TRIPLE_COLON;
    if (colons == 1 && lexer->lookahead == '?' && valid[CONDITIONAL_COLON]) {
        advance(lexer);
        if (lexer->lookahead == '?') advance(lexer);
        type = CONDITIONAL_COLON;
    }
    // Only a flow pair has no ':::', so its ':' may touch a bracket or comma.
    bool ends = ends_token(lexer) || (!valid[TRIPLE_COLON] && is_flow_mark(lexer->lookahead));
    if (colons > 3 || !ends || !valid[type]) return false;
    lexer->mark_end(lexer);
    lexer->result_symbol = type;
    return true;
}

// What YAML's core schema reads a plain scalar as.
static enum TokenType classify(const char *text, uint32_t length, enum TokenType plain) {
    static const char *const nulls[] = {"~", "null", "Null", "NULL"};
    static const char *const booleans[] = {"true", "True", "TRUE", "false", "False", "FALSE"};
    for (unsigned i = 0; i < 4; i++) {
        if (strcmp(text, nulls[i]) == 0) return NULL_VALUE;
    }
    for (unsigned i = 0; i < 6; i++) {
        if (strcmp(text, booleans[i]) == 0) return BOOLEAN;
    }

    uint32_t i = 0;
    if (text[0] == '0' && (text[1] == 'x' || text[1] == 'o') && length > 2) {
        const char *digits = text[1] == 'x' ? "0123456789abcdefABCDEF" : "01234567";
        return strspn(text + 2, digits) == length - 2 ? NUMBER : plain;
    }
    if (text[i] == '-' || text[i] == '+') i++;
    static const char *const specials[] = {".inf", ".Inf", ".INF", ".nan", ".NaN", ".NAN"};
    for (unsigned k = 0; k < 6; k++) {
        if (strcmp(k < 3 ? text + i : text, specials[k]) == 0) return NUMBER;
    }
    uint32_t whole = (uint32_t)strspn(text + i, "0123456789");
    i += whole;
    uint32_t fraction = 0;
    if (text[i] == '.') {
        i++;
        fraction = (uint32_t)strspn(text + i, "0123456789");
        i += fraction;
    }
    if (whole + fraction == 0) return plain;
    if (text[i] == 'e' || text[i] == 'E') {
        i++;
        if (text[i] == '-' || text[i] == '+') i++;
        uint32_t exponent = (uint32_t)strspn(text + i, "0123456789");
        if (exponent == 0) return plain;
        i += exponent;
    }
    return i == length ? NUMBER : plain;
}

// YAML plain text. It goes on over deeper lines, up to ': ', ' #' or, in
// flow, a bracket or comma.
static bool scan_plain(Scanner *s, TSLexer *lexer, bool flow) {
    while (is_space(lexer->lookahead)) skip(lexer);
    int32_t c = lexer->lookahead;
    if (lexer->eof(lexer) || !can_start_plain(c)) return false;

    char text[32] = {0};
    uint32_t length = 0;
    int32_t parent = parent_column(s);
    bool after_space = false;
    bool any = false;
    for (;;) {
        c = lexer->lookahead;
        if (lexer->eof(lexer)) break;
        if (is_space(c)) {
            bool crossed = false;
            while (is_space(lexer->lookahead)) {
                crossed |= is_break(lexer->lookahead);
                advance(lexer);
            }
            if (lexer->eof(lexer)) break;
            if (crossed && !flow && (int32_t)lexer->get_column(lexer) <= parent) break;
            after_space = true;
            continue;
        }
        if (c == '#' && after_space) break;
        if (flow && is_flow_mark(c)) break;
        if (c == ':' || ((c == '-' || c == '?') && !any)) {
            // Part of the text unless a space follows.
            uint32_t run = 0;
            do {
                advance(lexer);
                run++;
            } while (c == ':' && lexer->lookahead == ':');
            if (c == ':') {
                while (lexer->lookahead == '?') {
                    advance(lexer);
                    run++;
                }
            }
            if (ends_token(lexer) || (flow && is_flow_mark(lexer->lookahead))) break;
            if (after_space && length < sizeof text - 1) text[length++] = ' ';
            for (; run > 0 && length < sizeof text - 1; run--) text[length++] = (char)c;
        } else {
            if (after_space && length < sizeof text - 1) text[length++] = ' ';
            if (length < sizeof text - 1) text[length++] = c < 128 ? (char)c : '?';
            advance(lexer);
        }
        after_space = false;
        any = true;
        lexer->mark_end(lexer);
    }
    if (!any) return false;
    lexer->result_symbol = classify(text, length, flow ? FLOW_PLAIN : PLAIN);
    return true;
}

// The lines under a block scalar's header that are deeper than its parent.
static bool scan_block_scalar_content(Scanner *s, TSLexer *lexer) {
    int32_t parent = parent_column(s);
    while (!is_break(lexer->lookahead) && !lexer->eof(lexer)) skip(lexer);
    bool any = false;
    for (;;) {
        while (is_space(lexer->lookahead)) {
            if (any) {
                advance(lexer);
            } else {
                skip(lexer);
            }
        }
        if (lexer->eof(lexer) || (int32_t)lexer->get_column(lexer) <= parent) break;
        while (!is_break(lexer->lookahead) && !lexer->eof(lexer)) advance(lexer);
        lexer->mark_end(lexer);
        any = true;
    }
    lexer->result_symbol = BLOCK_SCALAR_CONTENT;
    return any;
}

// '$(' in a string, when its ')' comes before the string ends.
static bool scan_interpolation_start(TSLexer *lexer) {
    advance(lexer);
    if (lexer->lookahead != '(') return false;
    advance(lexer);
    lexer->mark_end(lexer);
    for (int depth = 1; depth > 0;) {
        int32_t c = lexer->lookahead;
        if (c == '"' || c == '\\' || lexer->eof(lexer)) return false;
        if (c == '(') depth++;
        if (c == ')') depth--;
        advance(lexer);
    }
    lexer->result_symbol = INTERPOLATION_START;
    return true;
}

static bool scan(Scanner *s, TSLexer *lexer, const bool *valid) {
    bool recovering = valid[ERROR_SENTINEL];
    if (!recovering) {
        // Inside a string nothing else applies, spaces included.
        if (valid[INTERPOLATION_START]) return lexer->lookahead == '$' && scan_interpolation_start(lexer);
        if (valid[BLOCK_SCALAR_CONTENT] && scan_block_scalar_content(s, lexer)) return true;
        if (valid[BLOCK_SCALAR_CONTENT]) return false;
    }

    bool colon = valid[COLON] || valid[DOUBLE_COLON];
    if (!recovering && (valid[PLAIN] || valid[FLOW_PLAIN])) return scan_plain(s, lexer, valid[FLOW_PLAIN]);
    bool block = valid[CODE_MAPPING_START] || valid[DATA_MAPPING_START] || valid[SEQUENCE_START] || valid[BLOCK_END] ||
                 valid[SEPARATOR] || valid[DASH] || valid[DOCUMENT_START] || valid[PLAIN_START] ||
                 valid[TEXT_KEY_START] ||
                 valid[BLOCK_SCALAR_HEADER];
    if (colon) {
        // A line break matters to the block tokens, so leave it for them.
        while (block ? is_blank(lexer->lookahead) : is_space(lexer->lookahead)) skip(lexer);
        if (lexer->lookahead == ':') return scan_colon(lexer, valid);
    }
    return block && scan_block(s, lexer, valid);
}

void *tree_sitter_ys_external_scanner_create(void) {
    Scanner *s = ts_calloc(1, sizeof(Scanner));
    array_init(&s->blocks);
    return s;
}

void tree_sitter_ys_external_scanner_destroy(void *payload) {
    Scanner *s = payload;
    array_delete(&s->blocks);
    ts_free(s);
}

unsigned tree_sitter_ys_external_scanner_serialize(void *payload, char *buffer) {
    Scanner *s = payload;
    unsigned size = (unsigned)(s->blocks.size * sizeof(Block));
    if (size > 0) memcpy(buffer, s->blocks.contents, size);
    return size;
}

void tree_sitter_ys_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {
    Scanner *s = payload;
    array_clear(&s->blocks);
    if (length == 0) return;
    array_reserve(&s->blocks, length / sizeof(Block));
    memcpy(s->blocks.contents, buffer, length);
    s->blocks.size = length / sizeof(Block);
}

bool tree_sitter_ys_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid_symbols) {
    return scan(payload, lexer, valid_symbols);
}
