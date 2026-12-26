#include "tree_sitter/parser.h"
#include <stdlib.h>
#include <string.h>

enum TokenType {
  DOLLAR_QUOTED_STRING_START_TAG,
  DOLLAR_QUOTED_STRING_END_TAG,
  DOLLAR_QUOTED_STRING,
  STATEMENT_END,
  ELSE_SEPARATOR,
  BATCH_END,
  SCRIPT_END,
  SET_OPTION_START,
  RANGE_START,
  MARGINALIA,
  ROUTINE_LANGUAGE,
  BODY_LANGUAGE,
  BODY_CONTINUES,
  CLAUSE_WORD_ALIAS,
  BACKSLASH_STRING,
  COPY_DATA,
  CLIENT_COMMAND,
  CUSTOM_DELIMITER,
  STATEMENT_TEXT,
  EVENT_SCHEDULE,
  HASH_OPERATOR,
  INTO_CLAUSE,
  ITEM_START,
  ERROR_SENTINEL
};

enum BodyLanguage {
  LANGUAGE_UNKNOWN,
  LANGUAGE_SQL,
  LANGUAGE_FOREIGN
};

#define MAX_TAG_LENGTH 500
#define MAX_WORD_LENGTH 20
#define MAX_DELIMITER_LENGTH 8
#define UNBALANCED_COMMENT_LOOKAHEAD 16384

// `tag` is the open dollar tag, `$` signs included.
// `recovery_mark` identifies the last place where error recovery got a
// zero-width token. The parser accepts such a token only when the scanner state
// changes, and one token for each place prevents an endless loop.
// `delimiter` is the text of the last MySQL `DELIMITER` line. It is empty when
// that text has only semicolons.
typedef struct LexerState {
  uint16_t recovery_mark;
  uint8_t body_language;
  uint8_t delimiter_length;
  char delimiter[MAX_DELIMITER_LENGTH];
  uint16_t tag_length;
  uint16_t tag[MAX_TAG_LENGTH];
} LexerState;

static void reset(LexerState *state) {
  state->recovery_mark = 0;
  state->body_language = LANGUAGE_UNKNOWN;
  state->delimiter_length = 0;
  state->tag_length = 0;
}

void *tree_sitter_sql_external_scanner_create(void) {
  LexerState *state = malloc(sizeof(LexerState));
  if (state != NULL) reset(state);
  return state;
}

void tree_sitter_sql_external_scanner_destroy(void *payload) {
  free(payload);
}

unsigned tree_sitter_sql_external_scanner_serialize(void *payload, char *buffer) {
  const LexerState *state = (const LexerState *)payload;
  if (state->recovery_mark == 0 && state->body_language == LANGUAGE_UNKNOWN &&
      state->delimiter_length == 0 && state->tag_length == 0) {
    return 0;
  }
  unsigned size = 0;
  buffer[size++] = (char)state->body_language;
  memcpy(buffer + size, &state->recovery_mark, sizeof(state->recovery_mark));
  size += (unsigned)sizeof(state->recovery_mark);
  buffer[size++] = (char)state->delimiter_length;
  memcpy(buffer + size, state->delimiter, state->delimiter_length);
  size += state->delimiter_length;
  unsigned tag_size = state->tag_length * (unsigned)sizeof(state->tag[0]);
  memcpy(buffer + size, state->tag, tag_size);
  return size + tag_size;
}

void tree_sitter_sql_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {
  LexerState *state = (LexerState *)payload;
  reset(state);
  unsigned header = 2 + (unsigned)sizeof(state->recovery_mark);
  if (length < header || length > TREE_SITTER_SERIALIZATION_BUFFER_SIZE) return;

  uint8_t body_language = (uint8_t)buffer[0];
  uint16_t recovery_mark;
  memcpy(&recovery_mark, buffer + 1, sizeof(recovery_mark));
  uint8_t delimiter_length = (uint8_t)buffer[header - 1];
  if (body_language > LANGUAGE_FOREIGN || delimiter_length > MAX_DELIMITER_LENGTH ||
      delimiter_length > length - header) return;
  header += delimiter_length;
  unsigned tag_size = length - header;
  if (tag_size > sizeof(state->tag) || tag_size % sizeof(state->tag[0]) != 0) return;

  state->body_language = body_language;
  state->recovery_mark = recovery_mark;
  state->delimiter_length = delimiter_length;
  memcpy(state->delimiter, buffer + header - delimiter_length, delimiter_length);
  state->tag_length = (uint16_t)(tag_size / sizeof(state->tag[0]));
  memcpy(state->tag, buffer + header, tag_size);
}

static void advance(TSLexer *lexer) {
  lexer->advance(lexer, false);
}

// The character classes do not use the C locale. `iswalnum` gives different
// results for letters outside ASCII on Linux and Windows.
static bool is_space(int32_t c) {
  return c == ' ' || (c >= '\t' && c <= '\r') || c == 0x85 || c == 0xA0 || c == 0x1680 ||
         (c >= 0x2000 && c <= 0x200A) || c == 0x2028 || c == 0x2029 || c == 0x202F || c == 0x205F ||
         c == 0x3000 || c == 0xFEFF;
}

static bool is_digit(int32_t c) {
  return c >= '0' && c <= '9';
}

static bool is_name_start(int32_t c) {
  return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || c == '_' || (c >= 0xC0 && !is_space(c));
}

static bool is_word_char(int32_t c) {
  return is_name_start(c) || is_digit(c) || c == '@' || c == '#' || c == '$';
}

static int32_t lower(int32_t c) {
  return c >= 'A' && c <= 'Z' ? c + ('a' - 'A') : c;
}

static bool finish(TSLexer *lexer, enum TokenType symbol) {
  lexer->result_symbol = symbol;
  return true;
}

// Zero-width tokens right after an error need a state change to be accepted.
static bool finish_empty(LexerState *state, TSLexer *lexer, enum TokenType symbol) {
  if (state->recovery_mark != 0) state->recovery_mark |= 1;
  if (symbol == STATEMENT_END) state->body_language = LANGUAGE_UNKNOWN;
  return finish(lexer, symbol);
}

static void skip_spaces(TSLexer *lexer) {
  while (!lexer->eof(lexer) && is_space(lexer->lookahead)) advance(lexer);
}

// Block comments nest in T-SQL and PostgreSQL but not in MySQL and SQLite.
// When the nested comment does not close, the first `*/` ends the comment.
static bool scan_block_comment(TSLexer *lexer) {
  unsigned depth = 1;
  unsigned after_first_close = 0;
  bool closed = false;
  while (!lexer->eof(lexer)) {
    int32_t c = lexer->lookahead;
    advance(lexer);
    if (closed && ++after_first_close > UNBALANCED_COMMENT_LOOKAHEAD) break;
    if (c == '*' && lexer->lookahead == '/') {
      advance(lexer);
      if (--depth == 0 || !closed) lexer->mark_end(lexer);
      closed = true;
      if (depth == 0) break;
    } else if (c == '/' && lexer->lookahead == '*') {
      advance(lexer);
      depth++;
    }
  }
  return closed;
}

// Returns false when a `-` or `/` that does not open a comment was consumed.
static bool skip_spaces_and_comments(TSLexer *lexer) {
  while (true) {
    skip_spaces(lexer);
    if (lexer->lookahead == '-') {
      advance(lexer);
      if (lexer->lookahead != '-') return false;
      while (!lexer->eof(lexer) && lexer->lookahead != '\n') advance(lexer);
    } else if (lexer->lookahead == '/') {
      advance(lexer);
      if (lexer->lookahead != '*') return false;
      advance(lexer);
      bool star = false;
      while (!lexer->eof(lexer) && !(star && lexer->lookahead == '/')) {
        star = lexer->lookahead == '*';
        advance(lexer);
      }
      if (!lexer->eof(lexer)) advance(lexer);
    } else {
      return true;
    }
  }
}

// Reads one word in lower case and returns whether a word was present.
// A word that is too long or not ASCII becomes empty.
static bool read_word(TSLexer *lexer, char word[MAX_WORD_LENGTH + 1]) {
  size_t length = 0;
  while (!lexer->eof(lexer) && is_word_char(lexer->lookahead)) {
    int32_t c = lower(lexer->lookahead);
    if (length < MAX_WORD_LENGTH && c < 128) {
      word[length++] = (char)c;
    } else {
      length = MAX_WORD_LENGTH + 1;
    }
    advance(lexer);
  }
  word[length <= MAX_WORD_LENGTH ? length : 0] = '\0';
  return length > 0;
}

static bool word_in(const char *word, const char *const *words, size_t count) {
  for (size_t i = 0; i < count; i++) {
    if (strcmp(word, words[i]) == 0) return true;
  }
  return false;
}

#define WORD_IN(word, words) word_in(word, words, sizeof(words) / sizeof((words)[0]))

// PostgreSQL allows names only. `$.$` and `$-$` are also in use.
static bool is_tag_start(int32_t c) {
  return is_name_start(c) || c == '.' || c == '-';
}

// Reads `$$` or `$name$`. Returns its length, or 0 when there is no tag.
static uint16_t read_tag(TSLexer *lexer, uint16_t tag[MAX_TAG_LENGTH]) {
  uint16_t length = 0;
  if (lexer->lookahead != '$') return 0;
  tag[length++] = '$';
  advance(lexer);
  if (lexer->lookahead != '$' && !is_tag_start(lexer->lookahead)) return 0;
  while (!lexer->eof(lexer) && lexer->lookahead != '$') {
    int32_t c = lexer->lookahead;
    if (!(is_tag_start(c) || is_digit(c)) || c > 0xFFFF || length + 1 >= MAX_TAG_LENGTH) return 0;
    tag[length++] = (uint16_t)c;
    advance(lexer);
  }
  if (lexer->eof(lexer)) return 0;
  tag[length++] = '$';
  advance(lexer);
  return length;
}

static bool scan_past_tag(TSLexer *lexer, const uint16_t *tag, uint16_t length) {
  while (!lexer->eof(lexer)) {
    if (lexer->lookahead != '$') {
      advance(lexer);
      continue;
    }
    advance(lexer);
    uint16_t matched = 1;
    while (matched < length && lexer->lookahead == tag[matched] && !lexer->eof(lexer)) {
      advance(lexer);
      matched++;
    }
    if (matched == length) return true;
  }
  return false;
}

static bool scan_dollar_string(TSLexer *lexer, const uint16_t *tag, uint16_t length) {
  if (!scan_past_tag(lexer, tag, length)) return false;
  lexer->mark_end(lexer);
  return finish(lexer, DOLLAR_QUOTED_STRING);
}

static enum BodyLanguage classify_language(const char *name) {
  static const char *const sql[] = {"sql", "plpgsql", "plsql", "edbspl", "tsql", "pltsql"};
  return WORD_IN(name, sql) ? LANGUAGE_SQL : LANGUAGE_FOREIGN;
}

static bool read_language_name(TSLexer *lexer, char word[MAX_WORD_LENGTH + 1]) {
  int32_t quote = lexer->lookahead == '\'' || lexer->lookahead == '"' ? lexer->lookahead : 0;
  if (quote != 0) advance(lexer);
  if (!read_word(lexer, word)) return false;
  if (quote == 0) return true;
  if (lexer->lookahead != quote) return false;
  advance(lexer);
  return true;
}

// `LANGUAGE` can follow the body. Without it, PostgreSQL reads a `DO` body as
// PL/pgSQL.
static enum BodyLanguage language_after_body(TSLexer *lexer) {
  uint16_t tag[MAX_TAG_LENGTH];
  uint16_t length = read_tag(lexer, tag);
  if (length == 0 || !scan_past_tag(lexer, tag, length)) return LANGUAGE_SQL;
  char word[MAX_WORD_LENGTH + 1];
  while (skip_spaces_and_comments(lexer) && read_word(lexer, word)) {
    if (strcmp(word, "language") != 0) continue;
    skip_spaces(lexer);
    return read_language_name(lexer, word) ? classify_language(word) : LANGUAGE_SQL;
  }
  return LANGUAGE_SQL;
}

// During error recovery the first word is the only evidence that is available.
static bool body_starts_with_sql(TSLexer *lexer) {
  static const char *const body_start[] = {
    "begin", "declare", "select", "insert", "update", "delete", "with", "values",
    "create", "alter", "drop", "truncate", "merge", "call", "grant", "revoke",
  };
  if (!skip_spaces_and_comments(lexer)) return false;
  if (lexer->lookahead == '<' || lexer->lookahead == '(') return true;
  char word[MAX_WORD_LENGTH + 1];
  return read_word(lexer, word) && WORD_IN(word, body_start);
}

static bool scan_dollar(LexerState *state, TSLexer *lexer, const bool *valid_symbols) {
  bool recovering = valid_symbols[ERROR_SENTINEL];
  if (state->tag_length == 0 && !recovering && valid_symbols[BODY_LANGUAGE] &&
      state->body_language == LANGUAGE_UNKNOWN) {
    state->body_language = (uint8_t)language_after_body(lexer);
    return finish(lexer, BODY_LANGUAGE);
  }

  uint16_t tag[MAX_TAG_LENGTH];
  uint16_t length = read_tag(lexer, tag);
  if (length == 0) return false;

  if (state->tag_length == length && memcmp(tag, state->tag, length * sizeof(tag[0])) == 0) {
    if (valid_symbols[STATEMENT_END] && !recovering) return finish_empty(state, lexer, STATEMENT_END);
    if (!valid_symbols[DOLLAR_QUOTED_STRING_END_TAG]) return false;
    lexer->mark_end(lexer);
    state->tag_length = 0;
    return finish(lexer, DOLLAR_QUOTED_STRING_END_TAG);
  }

  if (state->tag_length == 0 && valid_symbols[DOLLAR_QUOTED_STRING_START_TAG]) {
    lexer->mark_end(lexer);
    enum BodyLanguage language = (enum BodyLanguage)state->body_language;
    state->body_language = LANGUAGE_UNKNOWN;
    bool is_sql = !valid_symbols[DOLLAR_QUOTED_STRING] || language == LANGUAGE_SQL ||
                  (language == LANGUAGE_UNKNOWN && body_starts_with_sql(lexer));
    if (is_sql) {
      memcpy(state->tag, tag, length * sizeof(tag[0]));
      state->tag_length = length;
      return finish(lexer, DOLLAR_QUOTED_STRING_START_TAG);
    }
  }
  return valid_symbols[DOLLAR_QUOTED_STRING] && scan_dollar_string(lexer, tag, length);
}

static bool ends_value(TSLexer *lexer) {
  int32_t c = lexer->lookahead;
  return lexer->eof(lexer) || c == ',' || c == ')' || c == ';' || is_space(c);
}

// Whether the text after a quote can follow a complete string.
static bool follows_string(TSLexer *lexer, bool is_single_backslash) {
  static const char *const words[] = {
    "as", "from", "where", "and", "or", "then", "else", "end", "when", "escape", "collate", "is",
    "like", "in", "between", "not", "group", "order", "limit", "union", "having", "separator",
    "into", "on", "comment", "default", "loop", "using",
  };
  if (is_word_char(lexer->lookahead)) return false;
  if (is_single_backslash) return true;
  skip_spaces(lexer);
  char word[MAX_WORD_LENGTH + 1];
  return !read_word(lexer, word) || WORD_IN(word, words);
}

// MySQL escapes a quote with a backslash. In the other dialects a backslash is
// an ordinary character, so `'C:\'` is complete. The text after the quote shows
// which rule applies.
static bool scan_backslash_string(TSLexer *lexer) {
  int32_t quote = lexer->lookahead;
  bool escapes = false;
  bool is_first = true;
  advance(lexer);
  for (; !lexer->eof(lexer); is_first = false) {
    int32_t c = lexer->lookahead;
    advance(lexer);
    if (c == quote) {
      if (lexer->lookahead == quote) {
        advance(lexer);
        continue;
      }
      if (!escapes) return false;
      lexer->mark_end(lexer);
      return finish(lexer, BACKSLASH_STRING);
    }
    if (c != '\\') continue;
    if (lexer->lookahead != quote) {
      if (lexer->lookahead == '\\') advance(lexer);
      continue;
    }
    advance(lexer);
    if (escapes) continue;
    if (lexer->lookahead == quote) {
      advance(lexer);
      if (!ends_value(lexer)) continue;
      lexer->mark_end(lexer);
      return finish(lexer, BACKSLASH_STRING);
    }
    if (follows_string(lexer, is_first)) return false;
    escapes = true;
  }
  return false;
}

// Reads `;`, the rows of `COPY ... FROM stdin`, and the closing `\.` line.
static bool scan_copy_data(TSLexer *lexer) {
  advance(lexer);
  while (!lexer->eof(lexer) && lexer->lookahead != '\n') {
    if (!is_space(lexer->lookahead)) return false;
    advance(lexer);
  }
  while (!lexer->eof(lexer)) {
    advance(lexer);
    if (lexer->lookahead == '\\') {
      advance(lexer);
      if (lexer->lookahead == '.') {
        advance(lexer);
        if (lexer->lookahead == '\r') advance(lexer);
        if (lexer->eof(lexer) || lexer->lookahead == '\n') {
          lexer->mark_end(lexer);
          return finish(lexer, COPY_DATA);
        }
      }
    }
    while (!lexer->eof(lexer) && lexer->lookahead != '\n') advance(lexer);
  }
  return false;
}

static void skip_quoted(TSLexer *lexer, int32_t quote) {
  advance(lexer);
  while (!lexer->eof(lexer) && lexer->lookahead != quote) advance(lexer);
  if (!lexer->eof(lexer)) advance(lexer);
}

// `GO` separates batches only when it stands alone on its line, optionally
// with a repeat count or a comment.
static bool rest_of_line_closes_batch(TSLexer *lexer) {
  while (!lexer->eof(lexer) && lexer->lookahead != '\n' && is_space(lexer->lookahead)) advance(lexer);
  while (is_digit(lexer->lookahead)) advance(lexer);
  while (!lexer->eof(lexer) && lexer->lookahead != '\n' && is_space(lexer->lookahead)) advance(lexer);
  return lexer->eof(lexer) || lexer->lookahead == '\n' || lexer->lookahead == ';' ||
         lexer->lookahead == '-' || lexer->lookahead == '/';
}

// Whether the next word can follow a table or column alias.
static bool clause_follows_alias(TSLexer *lexer, const char *alias) {
  static const char *const words[] = {
    "from", "where", "on", "join", "inner", "cross", "outer", "natural", "order", "group", "having",
    "limit", "offset", "union", "except", "intersect", "window", "full", "for", "as", "using",
  };
  char word[MAX_WORD_LENGTH + 1];
  if (!read_word(lexer, word)) return false;
  if (strcmp(alias, "within") == 0 && strcmp(word, "group") == 0) return false;
  if (strcmp(word, "left") == 0 || strcmp(word, "right") == 0) {
    skip_spaces(lexer);
    return lexer->lookahead != '(';
  }
  return WORD_IN(word, words);
}

// A clause needs more text after its first word. A name can end there.
static bool scan_clause_word_alias(TSLexer *lexer, const char *word) {
  static const char *const words[] = {
    "option", "output", "pivot", "unpivot", "within", "offset", "indexed", "against", "ignore", "respect",
    "xor", "regexp", "rlike", "glob", "lock", "delete",
  };
  // `SET limit = 1` and `FETCH FROM c` start with these words.
  static const char *const statement_words[] = {"set", "use", "fetch"};
  if (WORD_IN(word, statement_words)) {
    if (lexer->lookahead == ',' || lexer->lookahead == ')' || lexer->lookahead == ';') {
      lexer->mark_end(lexer);
      return finish(lexer, CLAUSE_WORD_ALIAS);
    }
    if (strcmp(word, "fetch") != 0) return false;
    lexer->mark_end(lexer);
    if (!skip_spaces_and_comments(lexer)) return false;
    return clause_follows_alias(lexer, word) && finish(lexer, CLAUSE_WORD_ALIAS);
  }
  if (!WORD_IN(word, words)) return false;
  lexer->mark_end(lexer);
  if (!skip_spaces_and_comments(lexer)) return false;
  int32_t c = lexer->lookahead;
  bool ends = lexer->eof(lexer) || c == ',' || c == ')' || c == ';';
  return (ends || clause_follows_alias(lexer, word)) && finish(lexer, CLAUSE_WORD_ALIAS);
}

static bool is_module_keyword(const char *word) {
  static const char *const modules[] = {
    "procedure", "proc", "function", "view", "trigger", "schema", "or",
  };
  return WORD_IN(word, modules);
}

static bool starts_statement(TSLexer *lexer, const char *word, bool first_on_line, bool *starts_module) {
  static const char *const reserved[] = {
    "select", "insert", "update", "delete", "merge", "create", "alter", "drop",
    "truncate", "exec", "execute", "if", "while", "begin", "end", "else",
    "commit", "rollback", "declare", "set", "grant", "deny", "revoke",
  };
  static const char *const block_edges[] = {"begin", "end"};
  // `SELECT a execute FROM t` uses the word as an alias. `DELETE FROM t` does not.
  static const char *const before_clause[] = {"select", "delete"};
  static const char *const clauses[] = {"from", "where", "join", "inner"};
  // Reserved in T-SQL, but common column and table names in other dialects.
  static const char *const contextual[] = {
    "backup", "restore", "print", "return", "throw", "raiserror", "waitfor", "break", "continue",
    "open", "close", "deallocate", "goto", "revert", "checkpoint", "reconfigure",
    "dbcc", "kill",
  };
  static const char *const complete[] = {"return", "throw", "break", "continue"};
  static const char *const unreserved[] = {"revert", "checkpoint", "reconfigure", "dbcc", "kill", "backup", "restore"};
  char next[MAX_WORD_LENGTH + 1];
  if (starts_module != NULL) *starts_module = false;

  if (WORD_IN(word, reserved)) {
    if (!skip_spaces_and_comments(lexer)) return true;
    if (lexer->lookahead == ',') return false;
    if (WORD_IN(word, block_edges) && lexer->lookahead == ')') return false;
    if (WORD_IN(word, before_clause)) return true;
    bool has_next = read_word(lexer, next);
    if (has_next && starts_module != NULL &&
        (strcmp(word, "create") == 0 || strcmp(word, "alter") == 0)) {
      *starts_module = is_module_keyword(next);
    }
    return !(has_next && WORD_IN(next, clauses));
  }
  if (WORD_IN(word, contextual)) {
    if (WORD_IN(word, unreserved) && !first_on_line) return false;
    if (!skip_spaces_and_comments(lexer)) return true;
    int32_t c = lexer->lookahead;
    if (lexer->eof(lexer) || c == ';') return first_on_line || WORD_IN(word, complete);
    if (c == ',' || c == '=' || c == ')') return false;
    if (c == '.') {
      advance(lexer);
      return is_digit(lexer->lookahead);
    }
    return !clause_follows_alias(lexer, word);
  }
  if (strcmp(word, "use") == 0) {
    static const char *const index_hint[] = {"index", "key"};
    if (!skip_spaces_and_comments(lexer)) return false;
    if (!is_word_char(lexer->lookahead) && lexer->lookahead != '[' && lexer->lookahead != '"') return false;
    read_word(lexer, next);
    return !WORD_IN(next, index_hint);
  }
  if (strcmp(word, "fetch") == 0) {
    // `FETCH NEXT 5 ROWS` continues a query. `FETCH NEXT FROM c` reads a cursor.
    static const char *const row_count[] = {"next", "first"};
    if (!skip_spaces_and_comments(lexer)) return false;
    if (!read_word(lexer, next)) return false;
    if (!WORD_IN(next, row_count)) return true;
    skip_spaces(lexer);
    read_word(lexer, next);
    return strcmp(next, "from") == 0;
  }
  if (strcmp(word, "save") == 0) {
    static const char *const savepoint[] = {"tran", "transaction"};
    if (!skip_spaces_and_comments(lexer)) return false;
    read_word(lexer, next);
    return WORD_IN(next, savepoint);
  }
  if (strcmp(word, "enable") == 0 || strcmp(word, "disable") == 0) {
    if (!skip_spaces_and_comments(lexer)) return false;
    return read_word(lexer, next) && strcmp(next, "trigger") == 0;
  }
  if (strcmp(word, "bulk") == 0) {
    if (!skip_spaces_and_comments(lexer)) return false;
    return read_word(lexer, next) && strcmp(next, "insert") == 0;
  }
  return false;
}

// Module declarations must be the first statement of a T-SQL batch.
static bool declares_module(TSLexer *lexer, const char *word) {
  if (strcmp(word, "create") != 0 && strcmp(word, "alter") != 0) return false;
  char next[MAX_WORD_LENGTH + 1];
  skip_spaces(lexer);
  return read_word(lexer, next) && is_module_keyword(next);
}

// Statements after the `END` of a T-SQL procedure belong to the procedure until
// the next `GO`. A module declaration before that `GO` shows that the script
// does not separate its batches. `word` starts a statement.
static bool body_continues(
  TSLexer *lexer,
  char word[MAX_WORD_LENGTH + 1],
  bool starts_module
) {
  if (starts_module) return false;
  while (!lexer->eof(lexer)) {
    if (lexer->lookahead != '\n') {
      advance(lexer);
      continue;
    }
    skip_spaces(lexer);
    if (!read_word(lexer, word)) continue;
    if (strcmp(word, "go") == 0 && rest_of_line_closes_batch(lexer)) return true;
    if (declares_module(lexer, word)) return false;
  }
  return false;
}

static void skip_line(TSLexer *lexer) {
  while (!lexer->eof(lexer) && lexer->lookahead != '\n') advance(lexer);
}

// MySQL: `# text`. PostgreSQL has a `#` operator, so a line that can continue an
// expression is a comment only when its quotes do not pair up. A `#name` is a
// temporary table.
static bool scan_hash_comment(TSLexer *lexer, bool first_on_line, const bool *valid_symbols) {
  if (valid_symbols[ITEM_START] && !valid_symbols[ERROR_SENTINEL]) {
    while (!lexer->eof(lexer) && lexer->lookahead != '\n') advance(lexer);
    lexer->mark_end(lexer);
    return finish(lexer, MARGINALIA);
  }
  bool can_be_operator = valid_symbols[HASH_OPERATOR];
  while (lexer->lookahead == '#') advance(lexer);
  if (first_on_line && (lexer->lookahead == '-' || lexer->lookahead == '=')) can_be_operator = false;
  else if (!lexer->eof(lexer) && !is_space(lexer->lookahead)) return false;
  bool pairs = true;
  while (!lexer->eof(lexer) && lexer->lookahead != '\n') {
    if (lexer->lookahead == '\'') pairs = !pairs;
    advance(lexer);
  }
  if (can_be_operator && !first_on_line && pairs) return false;
  lexer->mark_end(lexer);
  return finish(lexer, MARGINALIA);
}

static void skip_blanks(TSLexer *lexer) {
  while (lexer->lookahead == ' ' || lexer->lookahead == '\t') advance(lexer);
}

// Whether the word that ends here started its line. The first line of a file
// has no line break before it. The column is slow to compute on a long line, so
// callers check the word first.
static bool word_starts_line(TSLexer *lexer, bool first_on_line, bool may_start_line, const char *word) {
  return first_on_line ||
         (may_start_line && lexer->get_column(lexer) == strlen(word));
}

// The text after `DELIMITER`. Only a text without letters, digits and quotes
// counts, because `DELIMITER ','` is also a `COPY` option.
static bool scan_delimiter_line(LexerState *state, TSLexer *lexer) {
  char delimiter[MAX_DELIMITER_LENGTH];
  uint8_t length = 0;
  bool only_semicolons = true;
  skip_blanks(lexer);
  while (!lexer->eof(lexer) && !is_space(lexer->lookahead)) {
    int32_t c = lexer->lookahead;
    if (c == 0 || strchr("/$;|\\#%&!^~@", (int)c) == NULL || c > 127 || length == MAX_DELIMITER_LENGTH) return false;
    only_semicolons = only_semicolons && c == ';';
    delimiter[length++] = (char)c;
    advance(lexer);
  }
  if (length == 0) return false;
  skip_line(lexer);
  lexer->mark_end(lexer);
  state->delimiter_length = only_semicolons ? 0 : length;
  memcpy(state->delimiter, delimiter, state->delimiter_length);
  return finish(lexer, CLIENT_COMMAND);
}

// sqlcmd: `:setvar name value`, `:r file.sql`, `:on error exit`.
static bool scan_sqlcmd_line(TSLexer *lexer, bool first_on_line, bool may_start_line) {
  static const char *const words[] = {":setvar", ":connect", ":listvar", ":serverlist", ":quit", ":on", ":r"};
  char word[MAX_WORD_LENGTH + 2] = ":";
  advance(lexer);
  if (!read_word(lexer, word + 1) || !WORD_IN(word, words)) return false;
  if (!word_starts_line(lexer, first_on_line, may_start_line, word)) return false;
  bool is_command = strcmp(word, ":on") != 0 && strcmp(word, ":r") != 0;
  if (strcmp(word, ":on") == 0) {
    skip_blanks(lexer);
    is_command = read_word(lexer, word) && strcmp(word, "error") == 0;
  } else if (strcmp(word, ":r") == 0 && (lexer->lookahead == ' ' || lexer->lookahead == '\t')) {
    skip_blanks(lexer);
    while (!lexer->eof(lexer) && !is_space(lexer->lookahead) && !is_command) {
      int32_t c = lexer->lookahead;
      is_command = c == '.' || c == '\\' || c == '/' || c == '"' || c == '$';
      advance(lexer);
    }
  }
  if (!is_command) return false;
  skip_line(lexer);
  lexer->mark_end(lexer);
  return finish(lexer, CLIENT_COMMAND);
}

// psql: `\connect db`, `\i file.sql`, `\gset`.
static bool scan_psql_command(TSLexer *lexer) {
  advance(lexer);
  if (!is_name_start(lexer->lookahead) && lexer->lookahead != '!' && lexer->lookahead != '?') return false;
  skip_line(lexer);
  lexer->mark_end(lexer);
  return finish(lexer, CLIENT_COMMAND);
}

static bool at_custom_delimiter(const LexerState *state, TSLexer *lexer) {
  for (uint8_t i = 0; i < state->delimiter_length; i++) {
    if (lexer->lookahead != state->delimiter[i]) return false;
    advance(lexer);
  }
  return state->delimiter_length != 0;
}

static bool scan_boundary(
  LexerState *state,
  TSLexer *lexer,
  const bool *valid_symbols,
  bool first_on_line,
  bool may_start_line
) {
  bool statement_end = valid_symbols[STATEMENT_END];
  bool starts_module;
  char word[MAX_WORD_LENGTH + 1];

  if (lexer->eof(lexer)) {
    if (valid_symbols[BATCH_END]) return finish_empty(state, lexer, BATCH_END);
    if (valid_symbols[SCRIPT_END]) return finish_empty(state, lexer, SCRIPT_END);
    return statement_end && finish_empty(state, lexer, STATEMENT_END);
  }

  if (lexer->lookahead == ';') {
    if (valid_symbols[ELSE_SEPARATOR] || valid_symbols[BODY_CONTINUES]) {
      advance(lexer);
      if (skip_spaces_and_comments(lexer) && read_word(lexer, word)) {
        if (valid_symbols[ELSE_SEPARATOR] && strcmp(word, "else") == 0) {
          return finish_empty(state, lexer, ELSE_SEPARATOR);
        }
        if (valid_symbols[BODY_CONTINUES] && starts_statement(lexer, word, true, &starts_module) &&
            body_continues(lexer, word, starts_module)) {
          return finish_empty(state, lexer, BODY_CONTINUES);
        }
      }
    }
    return statement_end && finish_empty(state, lexer, STATEMENT_END);
  }
  if (lexer->lookahead == ')') return statement_end && finish_empty(state, lexer, STATEMENT_END);

  if (!read_word(lexer, word)) return false;
  if (strcmp(word, "delimiter") == 0 &&
      word_starts_line(lexer, first_on_line, may_start_line, word)) {
    return scan_delimiter_line(state, lexer);
  }
  if (statement_end && lexer->lookahead == ':') {
    advance(lexer);
    bool is_label = lexer->lookahead != ':' && lexer->lookahead != '=';
    return is_label && finish_empty(state, lexer, STATEMENT_END);
  }
  if (strcmp(word, "else") == 0 && valid_symbols[ELSE_SEPARATOR]) {
    return finish_empty(state, lexer, ELSE_SEPARATOR);
  }
  // `SELECT a FROM t INTO x`: the target is a statement of its own. `INTO` in
  // the end of every query makes the parse table too large.
  if (statement_end && !valid_symbols[INTO_CLAUSE] && strcmp(word, "into") == 0) {
    return finish_empty(state, lexer, STATEMENT_END);
  }
  if (strcmp(word, "set") == 0 && valid_symbols[SET_OPTION_START]) {
    return finish_empty(state, lexer, SET_OPTION_START);
  }
  if (strcmp(word, "go") == 0) {
    if (!valid_symbols[BATCH_END] && !statement_end) return false;
    if (!first_on_line || !rest_of_line_closes_batch(lexer)) return false;
    return finish_empty(state, lexer, valid_symbols[BATCH_END] ? BATCH_END : STATEMENT_END);
  }
  if (valid_symbols[CLAUSE_WORD_ALIAS] &&
      (strcmp(word, "delete") == 0 || strcmp(word, "fetch") == 0)) {
    // INTO_CLAUSE distinguishes a SELECT list from a completed FROM clause.
    if (valid_symbols[INTO_CLAUSE] && !first_on_line) return scan_clause_word_alias(lexer, word);
  } else if (valid_symbols[CLAUSE_WORD_ALIAS] && scan_clause_word_alias(lexer, word)) {
    return true;
  }
  if (!starts_statement(lexer, word, first_on_line, &starts_module)) return false;
  if (valid_symbols[BODY_CONTINUES] && body_continues(lexer, word, starts_module)) {
    return finish_empty(state, lexer, BODY_CONTINUES);
  }
  return statement_end && finish_empty(state, lexer, STATEMENT_END);
}

// After a syntax error, the end of the statement lets the parser keep what it
// read before the error.
static bool scan_recovery_point(LexerState *state, TSLexer *lexer, bool first_on_line) {
  uint32_t hash = 2166136261u;
  if (!lexer->eof(lexer) && lexer->lookahead != ';') {
    char word[MAX_WORD_LENGTH + 1];
    if (!read_word(lexer, word)) return false;
    for (const char *c = word; *c != '\0'; c++) hash = (hash ^ (uint32_t)(unsigned char)*c) * 16777619u;
    bool is_batch_end = strcmp(word, "go") == 0 && first_on_line && rest_of_line_closes_batch(lexer);
    if (!is_batch_end && !starts_statement(lexer, word, first_on_line, NULL)) return false;
  }
  for (unsigned i = 0; i < 32 && !lexer->eof(lexer); i++) {
    hash = (hash ^ (uint32_t)lexer->lookahead) * 16777619u;
    advance(lexer);
  }
  uint16_t mark = (uint16_t)(((hash >> 16) ^ hash) & 0xFFFE);
  if (mark == 0) mark = 2;
  if ((state->recovery_mark & 0xFFFE) == mark) return false;
  state->recovery_mark = mark;
  state->body_language = LANGUAGE_UNKNOWN;
  return finish(lexer, STATEMENT_END);
}

static bool scan_range_start(TSLexer *lexer) {
  bool has_digit = false;
  if (lexer->lookahead == '-') advance(lexer);
  while (is_digit(lexer->lookahead)) {
    has_digit = true;
    advance(lexer);
  }
  if (!has_digit) return false;
  lexer->mark_end(lexer);
  if (lexer->lookahead != '.') return false;
  advance(lexer);
  return lexer->lookahead == '.' && finish(lexer, RANGE_START);
}

// The text between the name of a MySQL event and `DO`.
static bool scan_event_schedule(TSLexer *lexer) {
  if (lexer->lookahead == '.') return false;
  char word[MAX_WORD_LENGTH + 1];
  bool has_text = false;
  while (!lexer->eof(lexer) && lexer->lookahead != ';') {
    int32_t c = lexer->lookahead;
    if (is_word_char(c)) {
      read_word(lexer, word);
      if (strcmp(word, "do") == 0) return has_text && finish(lexer, EVENT_SCHEDULE);
    } else if (c == '\'' || c == '"') {
      skip_quoted(lexer, c);
    } else {
      advance(lexer);
      if (is_space(c)) continue;
    }
    lexer->mark_end(lexer);
    has_text = true;
  }
  return false;
}

// Reads one word, up to a `$` that can open a dollar tag or a delimiter.
static void read_text_word(TSLexer *lexer, char word[MAX_WORD_LENGTH + 1]) {
  size_t length = 0;
  while (!lexer->eof(lexer) && lexer->lookahead != '$' && is_word_char(lexer->lookahead)) {
    int32_t c = lower(lexer->lookahead);
    length = length < MAX_WORD_LENGTH && c < 128 ? length : MAX_WORD_LENGTH + 1;
    if (length < MAX_WORD_LENGTH) word[length++] = (char)c;
    advance(lexer);
  }
  word[length <= MAX_WORD_LENGTH ? length : 0] = '\0';
}

// Whether `word` ends the text of an administration statement. `END` and `ELSE`
// do so everywhere, and another statement starts on its own line.
static bool ends_statement_text(TSLexer *lexer, const char *word, const char *previous, bool line_start) {
  static const char *const statements[] = {
    "create", "alter", "drop", "select", "insert", "grant", "revoke", "comment",
  };
  static const char *const open_words[] = {
    "on", "or", "after", "before", "for", "by", "to", "from", "of", "with", "not", ",", "=",
  };
  static const char *const session_options[] = {
    "nocount", "xact_abort", "ansi_nulls", "ansi_padding", "ansi_warnings", "quoted_identifier",
    "identity_insert", "rowcount", "transaction",
  };
  char next[MAX_WORD_LENGTH + 1];
  if (strcmp(word, "end") == 0 || strcmp(word, "else") == 0) return true;
  if (!line_start || WORD_IN(previous, open_words)) return false;
  if (WORD_IN(word, statements) || strcmp(word, "delimiter") == 0) return true;
  if (strcmp(word, "go") == 0) return rest_of_line_closes_batch(lexer);
  if (strcmp(word, "set") == 0) {
    skip_spaces(lexer);
    return lexer->lookahead == '@' || (read_word(lexer, next) && WORD_IN(next, session_options));
  }
  if (strcmp(word, "if") == 0) {
    skip_spaces(lexer);
    if (!read_word(lexer, next)) return true;
    if (strcmp(next, "not") == 0) {
      skip_spaces(lexer);
      if (!read_word(lexer, next)) return true;
    }
    skip_spaces(lexer);
    return strcmp(next, "exists") != 0 || lexer->lookahead == '(';
  }
  if (strcmp(word, "exec") == 0 || strcmp(word, "execute") == 0) {
    static const char *const actions[] = {"function", "procedure"};
    skip_spaces(lexer);
    return !read_word(lexer, next) || !WORD_IN(next, actions);
  }
  return starts_statement(lexer, word, true, NULL);
}

// Reads a statement up to its delimiter or to the next statement. `ends_empty`
// allows a statement without more text.
static bool scan_statement_text(LexerState *state, TSLexer *lexer, bool line_start, bool ends_empty) {
  char word[MAX_WORD_LENGTH + 1];
  char previous[MAX_WORD_LENGTH + 1] = "";
  unsigned depth = 0;
  bool has_text = false;
  while (!lexer->eof(lexer)) {
    int32_t c = lexer->lookahead;
    if (is_space(c)) {
      if (c == '\n') line_start = true;
      advance(lexer);
      continue;
    }
    if (c == ';' && depth == 0) break;
    if (!has_text && (c == ':' || c == '=' || c == ',' || c == ')' || c == '.')) return false;
    if (state->delimiter_length != 0 && c == state->delimiter[0]) {
      if (at_custom_delimiter(state, lexer)) break;
    } else if (c == '-' || c == '/') {
      advance(lexer);
      if (c == '-' && lexer->lookahead == '-') {
        skip_line(lexer);
        continue;
      }
      if (c == '/' && lexer->lookahead == '*') {
        advance(lexer);
        while (!lexer->eof(lexer) && !(c == '*' && lexer->lookahead == '/')) {
          c = lexer->lookahead;
          advance(lexer);
        }
        if (!lexer->eof(lexer)) advance(lexer);
        continue;
      }
    } else if (is_word_char(c) && c != '$') {
      read_text_word(lexer, word);
      if (depth == 0 && ends_statement_text(lexer, word, previous, line_start)) break;
      memcpy(previous, word, sizeof(word));
    } else if (c == '\'' || c == '"') {
      skip_quoted(lexer, c);
      previous[0] = '\0';
    } else if (c == '$') {
      uint16_t tag[MAX_TAG_LENGTH];
      uint16_t length = read_tag(lexer, tag);
      if (length != 0) {
        if (state->tag_length == length && memcmp(tag, state->tag, length * sizeof(tag[0])) == 0) break;
        if (!scan_past_tag(lexer, tag, length)) break;
      }
    } else {
      if (c == '(') depth++;
      if (c == ')' && depth > 0) depth--;
      previous[0] = c == ',' || c == '=' ? (char)c : '\0';
      previous[1] = '\0';
      advance(lexer);
    }
    lexer->mark_end(lexer);
    has_text = true;
    line_start = false;
  }
  if (has_text) return finish(lexer, STATEMENT_TEXT);
  return ends_empty && finish_empty(state, lexer, STATEMENT_END);
}

bool tree_sitter_sql_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid_symbols) {
  LexerState *state = (LexerState *)payload;
  bool recovering = valid_symbols[ERROR_SENTINEL];
  bool boundary = valid_symbols[STATEMENT_END] || valid_symbols[ELSE_SEPARATOR] ||
                  valid_symbols[BATCH_END] || valid_symbols[SCRIPT_END] || valid_symbols[BODY_CONTINUES] || valid_symbols[CLAUSE_WORD_ALIAS];

  lexer->mark_end(lexer);
  // Tree-sitter skips a leading BOM before the first scanner call.
  bool may_start_line = valid_symbols[ITEM_START] || lexer->is_at_included_range_start(lexer);
  bool first_on_line = false;
  while (!lexer->eof(lexer) && is_space(lexer->lookahead)) {
    if (lexer->lookahead == '\n') first_on_line = true;
    lexer->advance(lexer, true);
  }

  if (state->delimiter_length != 0 && lexer->lookahead == state->delimiter[0]) {
    if (!at_custom_delimiter(state, lexer)) {
      if (state->delimiter[0] != '/' || lexer->lookahead != '*' || !valid_symbols[MARGINALIA]) return false;
      advance(lexer);
      return scan_block_comment(lexer) && finish(lexer, MARGINALIA);
    }
    if (valid_symbols[STATEMENT_END] && !recovering) return finish_empty(state, lexer, STATEMENT_END);
    lexer->mark_end(lexer);
    state->body_language = LANGUAGE_UNKNOWN;
    return finish(lexer, CUSTOM_DELIMITER);
  }
  if (lexer->lookahead == ':' && valid_symbols[CLIENT_COMMAND]) {
    return scan_sqlcmd_line(lexer, first_on_line, may_start_line);
  }
  if (lexer->lookahead == '\\' && valid_symbols[CLIENT_COMMAND]) {
    if (!valid_symbols[STATEMENT_END] || recovering) return scan_psql_command(lexer);
    return finish_empty(state, lexer, STATEMENT_END);
  }

  if (lexer->lookahead == '#' && valid_symbols[MARGINALIA]) {
    return scan_hash_comment(lexer, first_on_line, valid_symbols);
  }
  if (valid_symbols[EVENT_SCHEDULE] && !recovering) return scan_event_schedule(lexer);
  if (valid_symbols[STATEMENT_TEXT] && !recovering) {
    return scan_statement_text(state, lexer, first_on_line, valid_symbols[STATEMENT_END]);
  }
  if ((lexer->lookahead == '\'' || lexer->lookahead == '"') && valid_symbols[BACKSLASH_STRING]) return scan_backslash_string(lexer);
  if (lexer->lookahead == ';' && valid_symbols[COPY_DATA] && !recovering) {
    if (scan_copy_data(lexer)) return true;
    return valid_symbols[STATEMENT_END] && finish_empty(state, lexer, STATEMENT_END);
  }

  if (lexer->lookahead == '/' && valid_symbols[MARGINALIA]) {
    advance(lexer);
    if (lexer->lookahead != '*') return false;
    advance(lexer);
    return scan_block_comment(lexer) && finish(lexer, MARGINALIA);
  }
  if (lexer->lookahead == '$') return scan_dollar(state, lexer, valid_symbols);

  if (valid_symbols[ROUTINE_LANGUAGE] && !recovering) {
    char word[MAX_WORD_LENGTH + 1];
    if (!read_language_name(lexer, word)) return false;
    state->body_language = (uint8_t)classify_language(word);
    lexer->mark_end(lexer);
    return finish(lexer, ROUTINE_LANGUAGE);
  }
  if (!boundary) {
    if (lower(lexer->lookahead) == 'd' && valid_symbols[CLIENT_COMMAND]) {
      char word[MAX_WORD_LENGTH + 1];
      return read_word(lexer, word) && strcmp(word, "delimiter") == 0 &&
             word_starts_line(lexer, first_on_line, may_start_line, word) &&
             scan_delimiter_line(state, lexer);
    }
    return valid_symbols[RANGE_START] && scan_range_start(lexer);
  }

  return recovering ? scan_recovery_point(state, lexer, first_on_line)
                    : scan_boundary(state, lexer, valid_symbols, first_on_line, may_start_line);
}
