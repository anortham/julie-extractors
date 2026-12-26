export default grammar({
  name: 'sql',

  extras: $ => [
    /\s\n/,
    /\s/,
    $.comment,
    $.marginalia,
    $.client_command,
    $._custom_delimiter,
  ],


  externals: $ => [
    $._dollar_quoted_string_start_tag,
    $._dollar_quoted_string_end_tag,
    $._dollar_quoted_string,
    // Zero-width tokens that close a statement, a T-SQL batch, or the script.
    // One shared end token lets every statement context reuse the same states.
    $._statement_end,
    $._else_separator,
    $._batch_end,
    $._script_end,
    // `SET` after a function body is a function option, not a new statement.
    $._set_option_start,
    // The low bound of a PL/pgSQL `1..10` range.
    $._range_start,
    // Block comments nest in some dialects.
    $.marginalia,
    // The name after `LANGUAGE`. The scanner needs it to read the body.
    $._routine_language,
    // Zero-width: the scanner found the language in a clause after the body.
    $._body_language,
    // Zero-width: more statements of a T-SQL procedure follow its `END`.
    $._body_continues,
    // An alias that is also the first word of a clause, such as `t output`.
    $._clause_word_alias,
    // MySQL: a string that holds an escaped quote, such as 'It\'s'.
    $._backslash_string,
    // The rows between `COPY ... FROM stdin;` and the closing `\.` line.
    $.copy_data,
    // A line for the client program: `DELIMITER //`, `:setvar x y`, `\\connect db`.
    $.client_command,
    // The statement delimiter that a `DELIMITER` line sets.
    $._custom_delimiter,
    // The rest of a statement that gives no facts.
    $._statement_text,
    // The text between the name of a MySQL event and `DO`.
    $._event_schedule,
    // Never read. It tells the scanner where `#` can be an operator.
    $._hash_operator,
    // Never read. It tells the scanner where `INTO` continues a statement.
    $._into_clause,
    // Never read. It tells the scanner that `#` can only start a comment.
    $._item_start,
    $._error_sentinel,
  ],

  inline: $ => [$._alter_specifications, $._join_direction],

  conflicts: $ => [
    [$.object_reference, $._qualified_field],
    [$._column, $._qualified_field],
    [$.object_reference],
    [$.between_expression, $.binary_expression],
    [$.term, $.binary_expression, $.between_expression],
    [$.term, $.binary_expression],
    [$.tsql_option_name, $.identifier],
    [$.where, $.binary_expression, $.between_expression],
    [$.having, $.binary_expression, $.between_expression],
    [$.order_target, $.binary_expression, $.between_expression],
    [$.group_by, $.binary_expression, $.between_expression],
    [$.join, $.binary_expression, $.between_expression],
    [$.lateral_join, $.binary_expression, $.between_expression],
    [$.merge_statement, $._alias],
    [$.group_by],
    [$.table_action, $._column_name],
    [$.rename_column, $._column_name],
    [$._rowset_invocation],
    [$.time],
    [$.timestamp],
    [$._from_item],
    [$._column_name, $._key_constraint],
    [$._qualified_field, $.interval],
    [$.join],
    [$._statistics_reference, $.update_statistics_statement],
    [$.object_reference, $._column],
    [$.qualify, $.binary_expression, $.between_expression],
    [$._named_source, $._temporal_source],
  ],

  precedences: $ => [
    [
      'binary_is',
      'unary_not',
      'binary_exp',
      'unary_sign',
      'binary_times',
      'binary_plus',
      'unary_other',
      'binary_other',
      'binary_in',
      'binary_compare',
      'binary_relation',
      'pattern_matching',
      'between',
      'clause_connective',
      'clause_disjunctive',
      'compound_assignment',
    ],
  ],

  word: $ => $._identifier,

  rules: {
    program: $ => repeat(
      choice(
        seq(
          choice(
            $.transaction,
            $.block,
            $.declare_statement,
            $.statement,
            $.if_statement,
            $.return_statement,
          ),
          $._statement_end,
        ),
        $.go_statement,
        ';',
        $._item_start,
      ),
    ),

    // Identity aliases prevent Tree-sitter from inlining these shared reductions.
    _close_paren: _ => alias(')', ')'),
    _open_paren: _ => alias('(', '('),
    _dot: _ => alias('.', '.'),

    // T-SQL batch separator (sqlcmd/SSMS directive, not a SQL keyword)
    go_statement: $ => prec.right(seq(
      $._keyword_go,
      optional(field('count', alias($._natural_number, $.literal))),
    )),

    _keyword_go: _ => make_keyword("go"),

    keyword_select: _ => make_keyword("select"),
    keyword_delete: _ => make_keyword("delete"),
    keyword_insert: _ => make_keyword("insert"),
    keyword_replace: _ => make_keyword("replace"),
    keyword_update: _ => make_keyword("update"),
    keyword_throw: _ => make_keyword("throw"),
    keyword_raiserror: _ => make_keyword("raiserror"),
    keyword_waitfor: _ => make_keyword("waitfor"),
    keyword_delay: _ => make_keyword("delay"),
    keyword_break: _ => make_keyword("break"),
    keyword_continue: _ => make_keyword("continue"),
    keyword_apply: _ => make_keyword("apply"),
    keyword_pivot: _ => make_keyword("pivot"),
    keyword_unpivot: _ => make_keyword("unpivot"),
    keyword_within: _ => make_keyword("within"),
    keyword_fetch: _ => make_keyword("fetch"),
    keyword_target: _ => make_keyword("target"),
    keyword_source: _ => make_keyword("source"),
    keyword_cursor: _ => make_keyword("cursor"),
    keyword_open: _ => make_keyword("open"),
    keyword_close: _ => make_keyword("close"),
    keyword_deallocate: _ => make_keyword("deallocate"),
    keyword_prior: _ => make_keyword("prior"),
    keyword_goto: _ => make_keyword("goto"),
    keyword_absolute: _ => make_keyword("absolute"),
    keyword_relative: _ => make_keyword("relative"),
    keyword_attach: _ => make_keyword("attach"),
    keyword_detach: _ => make_keyword("detach"),
    keyword_constant: _ => make_keyword("constant"),
    keyword_rowtype: _ => make_keyword("rowtype"),
    keyword_call: _ => make_keyword("call"),
    keyword_lock: _ => make_keyword("lock"),
    keyword_mode: _ => make_keyword("mode"),
    keyword_loop: _ => make_keyword("loop"),
    keyword_elsif: _ => make_keyword("elsif"),
    keyword_elseif: _ => make_keyword("elseif"),
    keyword_foreach: _ => make_keyword("foreach"),
    keyword_slice: _ => make_keyword("slice"),
    keyword_reverse: _ => make_keyword("reverse"),
    keyword_exit: _ => make_keyword("exit"),
    keyword_raise: _ => make_keyword("raise"),
    keyword_perform: _ => make_keyword("perform"),
    keyword_get: _ => make_keyword("get"),
    keyword_stacked: _ => make_keyword("stacked"),
    keyword_diagnostics: _ => make_keyword("diagnostics"),
    keyword_exception: _ => make_keyword("exception"),
    keyword_handler: _ => make_keyword("handler"),
    keyword_assert: _ => make_keyword("assert"),
    keyword_alias: _ => make_keyword("alias"),
    keyword_inherits: _ => make_keyword("inherits"),
    keyword_partitions: _ => make_keyword("partitions"),
    keyword_preserve: _ => make_keyword("preserve"),
    keyword_masked: _ => make_keyword("masked"),
    keyword_revert: _ => make_keyword("revert"),
    keyword_checkpoint: _ => make_keyword("checkpoint"),
    keyword_reconfigure: _ => make_keyword("reconfigure"),
    keyword_work: _ => make_keyword("work"),
    keyword_login: _ => make_keyword("login"),
    keyword_override: _ => make_keyword("override"),
    keyword_refresh: _ => make_keyword("refresh"),
    keyword_save: _ => make_keyword("save"),
    keyword_list: _ => make_keyword("list"),
    keyword_savepoint: _ => make_keyword("savepoint"),
    keyword_release: _ => make_keyword("release"),
    keyword_grouping: _ => make_keyword("grouping"),
    keyword_sets: _ => make_keyword("sets"),
    keyword_share: _ => make_keyword("share"),
    keyword_skip: _ => make_keyword("skip"),
    keyword_locked: _ => make_keyword("locked"),
    keyword_qualify: _ => make_keyword("qualify"),
    keyword_domain: _ => make_keyword("domain"),
    keyword_unlock: _ => make_keyword("unlock"),
    keyword_cluster: _ => make_keyword("cluster"),
    keyword_reindex: _ => make_keyword("reindex"),
    keyword_leave: _ => make_keyword("leave"),
    keyword_iterate: _ => make_keyword("iterate"),
    keyword_repeat: _ => make_keyword("repeat"),
    keyword_exclusive: _ => make_keyword("exclusive"),
    keyword_dbcc: _ => make_keyword("dbcc"),
    keyword_kill: _ => make_keyword("kill"),
    keyword_bulk: _ => make_keyword("bulk"),
    keyword_synonym: _ => make_keyword("synonym"),
    keyword_columnstore: _ => make_keyword("columnstore"),
    keyword_fulltext: _ => make_keyword("fulltext"),
    keyword_spatial: _ => make_keyword("spatial"),
    keyword_modulus: _ => make_keyword("modulus"),
    keyword_remainder: _ => make_keyword("remainder"),
    keyword_system: _ => make_keyword("system"),
    keyword_switch: _ => make_keyword("switch"),
    keyword_rebuild: _ => make_keyword("rebuild"),
    keyword_reorganize: _ => make_keyword("reorganize"),
    keyword_replica: _ => make_keyword("replica"),
    keyword_validate: _ => make_keyword("validate"),
    keyword_transfer: _ => make_keyword("transfer"),
    keyword_both: _ => make_keyword("both"),
    keyword_leading: _ => make_keyword("leading"),
    keyword_trailing: _ => make_keyword("trailing"),
    keyword_regexp: _ => make_keyword_choice("regexp", "rlike", "glob"),
    keyword_overriding: _ => make_keyword("overriding"),
    keyword_server: _ => make_keyword("server"),
    keyword_options: _ => make_keyword("options"),
    keyword_privileges: _ => make_keyword("privileges"),
    keyword_sequences: _ => make_keyword("sequences"),
    keyword_deterministic: _ => make_keyword("deterministic"),
    keyword_reads: _ => make_keyword("reads"),
    keyword_modifies: _ => make_keyword("modifies"),
    keyword_contains: _ => make_keyword("contains"),
    keyword_including: _ => make_keyword("including"),
    keyword_excluding: _ => make_keyword("excluding"),
    keyword_plan: _ => make_keyword("plan"),
    keyword_less: _ => make_keyword("less"),
    keyword_than: _ => make_keyword("than"),
    keyword_charset: _ => make_keyword("charset"),
    keyword_sql: _ => make_keyword("sql"),
    keyword_rowguidcol: _ => make_keyword("rowguidcol"),
    keyword_sparse: _ => make_keyword("sparse"),
    keyword_hidden: _ => make_keyword("hidden"),
    keyword_operator: _ => make_keyword("operator"),
    keyword_event: _ => make_keyword("event"),
    keyword_algorithm: _ => make_keyword("algorithm"),
    keyword_mapping: _ => make_keyword("mapping"),
    keyword_forward: _ => make_keyword("forward"),
    keyword_backward: _ => make_keyword("backward"),
    keyword_rollup: _ => make_keyword("rollup"),
    keyword_cube: _ => make_keyword("cube"),
    keyword_remote: _ => make_keyword("remote"),
    keyword_insensitive: _ => make_keyword("insensitive"),
    keyword_scroll: _ => make_keyword("scroll"),
    keyword_global: _ => make_keyword("global"),
    keyword_identified: _ => make_keyword("identified"),
    keyword_isnull: _ => make_keyword_choice("isnull", "notnull"),
    keyword_placing: _ => make_keyword("placing"),
    keyword_against: _ => make_keyword("against"),
    keyword_indexed: _ => make_keyword("indexed"),
    keyword_tablesample: _ => make_keyword("tablesample"),
    keyword_absent: _ => make_keyword("absent"),
    keyword_xmlnamespaces: _ => make_keyword("xmlnamespaces"),
    keyword_infile: _ => make_keyword("infile"),
    keyword_fn: _ => make_keyword("fn"),
    keyword_signed: _ => make_keyword("signed"),
    keyword_modulo: _ => make_keyword_choice("div", "mod"),
    keyword_contained: _ => make_keyword("contained"),
    keyword_expansion: _ => make_keyword("expansion"),
    keyword_dialog: _ => make_keyword("dialog"),
    keyword_conversation: _ => make_keyword("conversation"),
    keyword_prepared: _ => make_keyword("prepared"),
    keyword_signature: _ => make_keyword("signature"),
    keyword_load: _ => make_keyword("load"),
    keyword_respect: _ => make_keyword("respect"),
    keyword_abort: _ => make_keyword("abort"),
    keyword_fail: _ => make_keyword("fail"),
    keyword_rowid: _ => make_keyword("rowid"),
    keyword_pragma: _ => make_keyword("pragma"),
    keyword_query: _ => make_keyword("query"),
    keyword_textimage_on: _ => make_keyword("textimage_on"),
    keyword_truncate: _ => make_keyword("truncate"),
    keyword_merge: _ => make_keyword("merge"),
    keyword_show: _ => make_keyword("show"),
    keyword_unload: _ => make_keyword("unload"),
    keyword_into: _ => make_keyword("into"),
    keyword_overwrite: _ => make_keyword("overwrite"),
    keyword_values: _ => make_keyword("values"),
    keyword_value: _ => make_keyword("value"),
    keyword_next: _ => make_keyword("next"),
    keyword_matched: _ => make_keyword("matched"),
    keyword_set: _ => make_keyword("set"),
    keyword_nocount: _ => make_keyword("nocount"),
    keyword_xact_abort: _ => make_keyword("xact_abort"),
    keyword_from: _ => make_keyword("from"),
    keyword_left: _ => make_keyword("left"),
    keyword_right: _ => make_keyword("right"),
    keyword_inner: _ => make_keyword("inner"),
    keyword_full: _ => make_keyword("full"),
    keyword_outer: _ => make_keyword("outer"),
    keyword_cross: _ => make_keyword("cross"),
    keyword_join: _ => make_keyword("join"),
    keyword_lateral: _ => make_keyword("lateral"),
    keyword_natural: _ => make_keyword("natural"),
    keyword_on: _ => make_keyword("on"),
    keyword_off: _ => make_keyword("off"),
    keyword_where: _ => make_keyword("where"),
    keyword_order: _ => make_keyword("order"),
    keyword_group: _ => make_keyword("group"),
    keyword_partition: _ => make_keyword("partition"),
    keyword_by: _ => make_keyword("by"),
    keyword_having: _ => make_keyword("having"),
    keyword_desc: _ => make_keyword("desc"),
    keyword_asc: _ => make_keyword("asc"),
    keyword_limit: _ => make_keyword("limit"),
    keyword_top: _ => make_keyword("top"),
    keyword_percent: _ => make_keyword("percent"),
    keyword_ties: _ => make_keyword("ties"),
    keyword_offset: _ => make_keyword("offset"),
    keyword_primary: _ => make_keyword("primary"),
    keyword_create: _ => make_keyword("create"),
    keyword_alter: _ => make_keyword("alter"),
    keyword_change: _ => make_keyword("change"),
    keyword_analyze: _ => make_keyword("analyze"),
    keyword_explain: _ => make_keyword("explain"),
    keyword_verbose: _ => make_keyword("verbose"),
    keyword_modify: _ => make_keyword("modify"),
    keyword_drop: _ => make_keyword("drop"),
    keyword_add: _ => make_keyword("add"),
    keyword_table: _ => make_keyword("table"),
    keyword_tables: _ => make_keyword("tables"),
    keyword_view: _ => make_keyword("view"),
    keyword_policy: _ => make_keyword("policy"),
    keyword_column: _ => make_keyword("column"),
    keyword_columns: _ => make_keyword("columns"),
    keyword_materialized: _ => make_keyword("materialized"),
    keyword_tablespace: _ => make_keyword("tablespace"),
    keyword_split: _ => make_keyword("split"),
    keyword_tablets: _ => make_keyword("tablets"),
    keyword_sequence: _ => make_keyword("sequence"),
    keyword_increment: _ => make_keyword("increment"),
    keyword_minvalue: _ => make_keyword("minvalue"),
    keyword_maxvalue: _ => make_keyword("maxvalue"),
    keyword_max: _ => make_keyword("max"),
    keyword_none: _ => make_keyword("none"),
    keyword_owned: _ => make_keyword("owned"),
    keyword_start: _ => make_keyword("start"),
    keyword_period: _ => make_keyword("period"),
    keyword_system_time: _ => make_keyword("system_time"),
    keyword_restart: _ => make_keyword("restart"),
    keyword_key: _ => make_keyword("key"),
    keyword_duplicate: _ => make_keyword("duplicate"),
    keyword_as: _ => make_keyword("as"),
    keyword_distinct: _ => make_keyword("distinct"),
    keyword_constraint: _ => make_keyword("constraint"),
    keyword_filter: _ => make_keyword("filter"),
    keyword_cast: _ => make_keyword("cast"),
    keyword_separator: _ => make_keyword("separator"),
    keyword_case: _ => make_keyword("case"),
    keyword_when: _ => make_keyword("when"),
    keyword_then: _ => make_keyword("then"),
    keyword_else: _ => make_keyword("else"),
    keyword_end: _ => token(prec(1, make_keyword("end"))),
    keyword_in: _ => make_keyword("in"),
    keyword_and: _ => make_keyword("and"),
    keyword_or: _ => make_keyword_choice("or", "xor"),
    keyword_is: _ => make_keyword("is"),
    keyword_not: _ => make_keyword("not"),
    keyword_enable: _ => make_keyword("enable"),
    keyword_disable: _ => make_keyword("disable"),
    keyword_force: _ => make_keyword("force"),
    keyword_ignore: _ => make_keyword("ignore"),
    keyword_using: _ => make_keyword("using"),
    keyword_use: _ => make_keyword("use"),
    keyword_index: _ => make_keyword("index"),
    keyword_include: _ => make_keyword("include"),
    keyword_for: _ => make_keyword("for"),
    keyword_if: _ => make_keyword("if"),
    keyword_exists: _ => make_keyword("exists"),
    keyword_auto_increment: _ => make_keyword_choice("auto_increment", "autoincrement"),
    keyword_identity: _ => make_keyword("identity"),
    keyword_identity_insert: _ => make_keyword("identity_insert"),
    keyword_grant: _ => make_keyword("grant"),
    keyword_deny: _ => make_keyword("deny"),
    keyword_revoke: _ => make_keyword("revoke"),
    keyword_generated: _ => make_keyword("generated"),
    keyword_always: _ => make_keyword("always"),
    keyword_collate: _ => make_keyword("collate"),
    keyword_character: _ => make_keyword("character"),
    keyword_engine: _ => make_keyword("engine"),
    keyword_default: _ => make_keyword("default"),
    keyword_cascade: _ => make_keyword("cascade"),
    keyword_restrict: _ => make_keyword("restrict"),
    keyword_with: _ => make_keyword("with"),
    keyword_without: _ => make_keyword("without"),
    keyword_no: _ => make_keyword("no"),
    keyword_data: _ => make_keyword("data"),
    keyword_type: _ => make_keyword("type"),
    keyword_rename: _ => make_keyword("rename"),
    keyword_to: _ => make_keyword("to"),
    keyword_database: _ => make_keyword("database"),
    keyword_schema: _ => make_keyword("schema"),
    keyword_public: _ => make_keyword("public"),
    keyword_owner: _ => make_keyword("owner"),
    keyword_user: _ => make_keyword("user"),
    keyword_current_user: _ => make_keyword("current_user"),
    keyword_session_user: _ => make_keyword("session_user"),
    keyword_admin: _ => make_keyword("admin"),
    keyword_password: _ => make_keyword("password"),
    keyword_encrypted: _ => make_keyword("encrypted"),
    keyword_valid: _ => make_keyword("valid"),
    keyword_inherit: _ => make_keyword("inherit"),
    keyword_convert: _ => make_keyword("convert"),
    keyword_until: _ => make_keyword("until"),
    keyword_connection: _ => make_keyword("connection"),
    keyword_role: _ => make_keyword("role"),
    keyword_current_role: _ => make_keyword("current_role"),
    keyword_reset: _ => make_keyword("reset"),
    keyword_temp: _ => make_keyword("temp"),
    keyword_temporary: _ => make_keyword("temporary"),
    keyword_unlogged: _ => make_keyword("unlogged"),
    keyword_logged: _ => make_keyword("logged"),
    keyword_cycle: _ => make_keyword("cycle"),
    keyword_union: _ => make_keyword("union"),
    keyword_all: _ => make_keyword("all"),
    keyword_any: _ => make_keyword("any"),
    keyword_some: _ => make_keyword("some"),
    keyword_except: _ => make_keyword("except"),
    keyword_intersect: _ => make_keyword("intersect"),
    keyword_returning: _ => make_keyword("returning"),
    keyword_begin: _ => make_keyword("begin"),
    keyword_commit: _ => make_keyword("commit"),
    keyword_rollback: _ => make_keyword("rollback"),
    keyword_tran: _ => make_keyword("tran"),
    keyword_transaction: _ => make_keyword("transaction"),
    keyword_over: _ => make_keyword("over"),
    keyword_nulls: _ => make_keyword("nulls"),
    keyword_first: _ => make_keyword("first"),
    keyword_after: _ => make_keyword("after"),
    keyword_before: _ => make_keyword("before"),
    keyword_last: _ => make_keyword("last"),
    keyword_window: _ => make_keyword("window"),
    keyword_range: _ => make_keyword("range"),
    keyword_rows: _ => make_keyword("rows"),
    keyword_groups: _ => make_keyword("groups"),
    keyword_between: _ => make_keyword("between"),
    keyword_unbounded: _ => make_keyword("unbounded"),
    keyword_preceding: _ => make_keyword("preceding"),
    keyword_following: _ => make_keyword("following"),
    keyword_permissive: _ => make_keyword("permissive"),
    keyword_restrictive: _ => make_keyword("restrictive"),
    keyword_exclude: _ => make_keyword("exclude"),
    keyword_current: _ => make_keyword("current"),
    keyword_row: _ => make_keyword("row"),
    keyword_ties: _ => make_keyword("ties"),
    keyword_others: _ => make_keyword("others"),
    keyword_only: _ => make_keyword("only"),
    keyword_unique: _ => make_keyword("unique"),
    keyword_foreign: _ => make_keyword("foreign"),
    keyword_references: _ => make_keyword("references"),
    keyword_concurrently: _ => make_keyword("concurrently"),
    keyword_btree: _ => make_keyword("btree"),
    keyword_hash: _ => make_keyword("hash"),
    keyword_gist: _ => make_keyword("gist"),
    keyword_spgist: _ => make_keyword("spgist"),
    keyword_gin:  _ => make_keyword("gin"),
    keyword_brin: _ => make_keyword("brin"),
    keyword_like: _ => choice(make_keyword("like"),make_keyword("ilike")),
    keyword_similar: _ => make_keyword("similar"),
    keyword_unsigned: _ => make_keyword("unsigned"),
    keyword_zerofill: _ => make_keyword("zerofill"),
    keyword_conflict: _ => make_keyword("conflict"),
    keyword_do: _ => make_keyword("do"),
    keyword_nothing: _ => make_keyword("nothing"),
    keyword_high_priority: _ => make_keyword("high_priority"),
    keyword_low_priority: _ => make_keyword("low_priority"),
    keyword_delayed: _ => make_keyword("delayed"),
    keyword_recursive: _ => make_keyword("recursive"),
    keyword_cascaded: _ => make_keyword("cascaded"),
    keyword_local: _ => make_keyword("local"),
    keyword_current_timestamp: _ => make_keyword("current_timestamp"),
    keyword_check: _ => make_keyword("check"),
    keyword_nocheck: _ => make_keyword("nocheck"),
    keyword_option: _ => make_keyword("option"),
    keyword_vacuum: _ => make_keyword("vacuum"),
    keyword_wait: _ => make_keyword("wait"),
    keyword_nowait: _ => make_keyword("nowait"),
    keyword_attribute: _ => make_keyword("attribute"),
    keyword_authorization: _ => make_keyword("authorization"),
    keyword_action: _ => make_keyword("action"),
    keyword_extension: _ => make_keyword("extension"),
    keyword_copy: _ => make_keyword("copy"),
    keyword_stdin: _ => make_keyword("stdin"),
    keyword_freeze: _ => make_keyword("freeze"),
    keyword_escape: _ => make_keyword("escape"),
    keyword_encoding: _ => make_keyword("encoding"),
    keyword_force_quote: _ => make_keyword("force_quote"),
    keyword_quote: _ => make_keyword("quote"),
    keyword_force_null: _ => make_keyword("force_null"),
    keyword_force_not_null: _ => make_keyword("force_not_null"),
    keyword_header: _ => make_keyword("header"),
    keyword_match: _ => make_keyword("match"),
    keyword_program: _ => make_keyword("program"),
    keyword_plain: _ => make_keyword("plain"),
    keyword_extended: _ => make_keyword("extended"),
    keyword_main: _ => make_keyword("main"),
    keyword_storage: _ => make_keyword("storage"),
    keyword_compression: _ => make_keyword("compression"),
    keyword_while: _ => make_keyword("while"),

    keyword_trigger: _ => make_keyword('trigger'),
    keyword_function: _ => make_keyword("function"),
    keyword_returns: _ => make_keyword("returns"),
    keyword_return: _ => make_keyword("return"),
    keyword_setof: _ => make_keyword("setof"),
    keyword_atomic: _ => make_keyword("atomic"),
    keyword_declare: _ => make_keyword("declare"),
    keyword_language: _ => make_keyword("language"),
    keyword_immutable: _ => make_keyword("immutable"),
    keyword_stable: _ => make_keyword("stable"),
    keyword_volatile: _ => make_keyword("volatile"),
    keyword_leakproof: _ => make_keyword("leakproof"),
    keyword_parallel: _ => make_keyword("parallel"),
    keyword_safe: _ => make_keyword("safe"),
    keyword_unsafe: _ => make_keyword("unsafe"),
    keyword_restricted: _ => make_keyword("restricted"),
    keyword_called: _ => make_keyword("called"),
    keyword_input: _ => make_keyword("input"),
    keyword_strict: _ => make_keyword("strict"),
    keyword_cost: _ => make_keyword("cost"),
    keyword_rows: _ => make_keyword("rows"),
    keyword_support: _ => make_keyword("support"),
    keyword_definer: _ => make_keyword("definer"),
    keyword_invoker: _ => make_keyword("invoker"),
    keyword_security: _ => make_keyword("security"),
    keyword_version: _ => make_keyword("version"),
    keyword_extension: _ => make_keyword("extension"),
    keyword_out: _ => make_keyword("out"),
    keyword_inout: _ => make_keyword("inout"),
    keyword_variadic: _ => make_keyword("variadic"),
    keyword_ordinality: _ => make_keyword("ordinality"),

    keyword_session: _ => make_keyword("session"),
    keyword_isolation: _ => make_keyword("isolation"),
    keyword_level: _ => make_keyword("level"),
    keyword_serializable: _ => make_keyword("serializable"),
    keyword_repeatable: _ => make_keyword("repeatable"),
    keyword_read: _ => make_keyword("read"),
    keyword_write: _ => make_keyword("write"),
    keyword_committed: _ => make_keyword("committed"),
    keyword_uncommitted: _ => make_keyword("uncommitted"),
    keyword_deferrable: _ => make_keyword("deferrable"),
    keyword_names: _ => make_keyword("names"),
    keyword_at: _ => make_keyword("at"),
    keyword_zone: _ => make_keyword("zone"),
    keyword_immediate: _ => make_keyword("immediate"),
    keyword_deferred: _ => make_keyword("deferred"),
    keyword_constraints    : _ => make_keyword("constraints"),
    keyword_snapshot: _ => make_keyword("snapshot"),
    keyword_characteristics: _ => make_keyword("characteristics"),
    keyword_follows: _ => make_keyword("follows"),
    keyword_precedes: _ => make_keyword("precedes"),
    keyword_each: _ => make_keyword("each"),
    keyword_instead: _ => make_keyword("instead"),
    keyword_of: _ => make_keyword("of"),
    keyword_initially: _ => make_keyword("initially"),
    keyword_old: _ => make_keyword("old"),
    keyword_new: _ => make_keyword("new"),
    keyword_referencing: _ => make_keyword("referencing"),
    keyword_statement: _ => make_keyword("statement"),
    keyword_execute: _ => make_keyword("execute"),
    keyword_output: _ => make_keyword("output"),
    keyword_readonly: _ => make_keyword("readonly"),
    keyword_self: _ => make_keyword("self"),
    keyword_caller: _ => make_keyword("caller"),
    keyword_schemabinding: _ => make_keyword("schemabinding"),
    keyword_try: _ => make_keyword("try"),
    keyword_catch: _ => make_keyword("catch"),
    keyword_print: _ => make_keyword("print"),
    keyword_clustered: _ => make_keyword("clustered"),
    keyword_nonclustered: _ => make_keyword("nonclustered"),
    keyword_native_compilation: _ => make_keyword("native_compilation"),
    keyword_exec: _ => /[eE][xX][eE][cC]/,
    keyword_procedure: _ => make_keyword_choice("procedure", "proc"),
    keyword_object_id: _ => make_keyword("object_id"),

    // Hive Keywords
    keyword_external: _ => make_keyword("external"),
    keyword_stored: _ => make_keyword("stored"),
    keyword_virtual: _ => make_keyword("virtual"),
    keyword_persisted: _ => make_keyword("persisted"),
    keyword_cached: _ => make_keyword("cached"),
    keyword_uncached: _ => make_keyword("uncached"),
    keyword_replication: _ => make_keyword("replication"),
    keyword_tblproperties: _ => make_keyword("tblproperties"),
    keyword_compute: _ => make_keyword("compute"),
    keyword_stats: _ => make_keyword("stats"),
    keyword_statistics: _ => make_keyword("statistics"),
    keyword_optimize: _ => make_keyword("optimize"),
    keyword_rewrite: _ => make_keyword("rewrite"),
    keyword_bin_pack: _ => make_keyword("bin_pack"),
    keyword_incremental: _ => make_keyword("incremental"),
    keyword_location: _ => make_keyword("location"),
    keyword_partitioned: _ => make_keyword("partitioned"),
    keyword_comment: _ => make_keyword("comment"),
    keyword_sort: _ => make_keyword("sort"),
    keyword_format: _ => make_keyword("format"),
    keyword_delimited: _ => make_keyword("delimited"),
    keyword_delimiter: _ => make_keyword("delimiter"),
    keyword_fields: _ => make_keyword("fields"),
    keyword_terminated: _ => make_keyword("terminated"),
    keyword_escaped: _ => make_keyword("escaped"),
    keyword_lines: _ => make_keyword("lines"),
    keyword_cache: _ => make_keyword("cache"),
    keyword_metadata: _ => make_keyword("metadata"),
    keyword_noscan: _ => make_keyword("noscan"),

    // Hive file formats
    keyword_parquet: _ => make_keyword("parquet"),
    keyword_rcfile: _ => make_keyword("rcfile"),
    keyword_csv: _ => make_keyword("csv"),
    keyword_textfile: _ => make_keyword("textfile"),
    keyword_avro: _ => make_keyword("avro"),
    keyword_sequencefile: _ => make_keyword("sequencefile"),
    keyword_orc: _ => make_keyword("orc"),
    keyword_avro: _ => make_keyword("avro"),
    keyword_jsonfile: _ => make_keyword("jsonfile"),

    // Operators
    is_not: $ => prec.left(seq($.keyword_is, $.keyword_not)),
    not_like: $ => seq($.keyword_not, choice($.keyword_like, $.keyword_regexp)),
    similar_to: $ => seq($.keyword_similar, $.keyword_to),
    not_similar_to: $ => seq($.keyword_not, $.keyword_similar, $.keyword_to),
    distinct_from: $ => seq($.keyword_is, $.keyword_distinct, $.keyword_from),
    not_distinct_from: $ => seq($.keyword_is, $.keyword_not, $.keyword_distinct, $.keyword_from),

    _temporary: $ => choice($.keyword_temp, $.keyword_temporary),
    _not_null: $ => seq($.keyword_not, $.keyword_null),
    _primary_key: $ => seq(
      $.keyword_primary,
      $.keyword_key,
      optional(choice($.keyword_clustered, $.keyword_nonclustered)),
    ),
    _if_exists: $ => seq($.keyword_if, $.keyword_exists),
    _if_not_exists: $ => seq($.keyword_if, $.keyword_not, $.keyword_exists),
    _or_replace: $ => seq($.keyword_or, choice($.keyword_replace, $.keyword_alter)),
    _default_null: $ => seq($.keyword_default, $.keyword_null),
    _current_row: $ => seq($.keyword_current, $.keyword_row),
    _exclude_current_row: $ => seq($.keyword_exclude, $.keyword_current, $.keyword_row),
    _exclude_group: $ => seq($.keyword_exclude, $.keyword_group),
    _exclude_no_others: $ => seq($.keyword_exclude, $.keyword_no, $.keyword_others),
    _exclude_ties: $ => seq($.keyword_exclude, $.keyword_ties),
    _check_option: $ => seq($.keyword_check, $.keyword_option),
    direction: $ => choice($.keyword_desc, $.keyword_asc),

    // Types
    keyword_null: _ => make_keyword("null"),
    keyword_true: _ => make_keyword("true"),
    keyword_false: _ => make_keyword("false"),

    keyword_boolean: _ => make_keyword("boolean"),
    keyword_bit: _ => make_keyword("bit"),
    keyword_binary: _ => make_keyword("binary"),
    keyword_varbinary: _ => make_keyword("varbinary"),
    keyword_image: _ => make_keyword("image"),

    keyword_smallserial: _ => choice(make_keyword("smallserial"),make_keyword("serial2")),
    keyword_serial: _ => choice(make_keyword("serial"),make_keyword("serial4")),
    keyword_bigserial: _ => choice(make_keyword("bigserial"),make_keyword("serial8")),
    keyword_tinyint: _ => choice(make_keyword("tinyint"),make_keyword("int1")),
    keyword_smallint: _ => choice(make_keyword("smallint"),make_keyword("int2")),
    keyword_mediumint: _ => choice(make_keyword("mediumint"),make_keyword("int3")),
    keyword_int: _ => choice(make_keyword("int"), make_keyword("integer"), make_keyword("int4")),
    keyword_bigint: _ => choice(make_keyword("bigint"),make_keyword("int8")),
    keyword_decimal: _ => make_keyword("decimal"),
    keyword_numeric: _ => make_keyword("numeric"),
    keyword_real: _ => choice(make_keyword("real"),make_keyword("float4")),
    keyword_float: _ => make_keyword("float"),
    keyword_double: _ => make_keyword("double"),
    keyword_precision: _ => make_keyword("precision"),
    keyword_inet: _ => make_keyword("inet"),

    keyword_money: _ => make_keyword("money"),
    keyword_smallmoney: _ => make_keyword("smallmoney"),
    keyword_varying: _ => make_keyword("varying"),

    keyword_char: _ => choice(make_keyword("char"), make_keyword("character")),
    keyword_nchar: _ => make_keyword("nchar"),
    keyword_varchar: $ => choice(
      make_keyword("varchar"),
      seq(
        make_keyword("character"),
        $.keyword_varying,
      )
    ),
    keyword_nvarchar: _ => make_keyword("nvarchar"),
    keyword_text: _ => make_keyword("text"),
    keyword_string: _ => make_keyword("string"),
    keyword_uuid: _ => make_keyword("uuid"),

    keyword_json: _ => make_keyword("json"),
    keyword_jsonb: _ => make_keyword("jsonb"),
    keyword_xml: _ => make_keyword("xml"),

    keyword_bytea: _ => make_keyword("bytea"),

    keyword_enum: _ => make_keyword("enum"),

    keyword_date: _ => make_keyword("date"),
    keyword_datetime: _ => make_keyword("datetime"),
    keyword_datetime2: _ => make_keyword("datetime2"),
    keyword_smalldatetime: _ => make_keyword("smalldatetime"),
    keyword_datetimeoffset: _ => make_keyword("datetimeoffset"),
    keyword_time: _ => make_keyword("time"),
    keyword_timestamp: _ => make_keyword("timestamp"),
    keyword_timestamptz: _ => make_keyword('timestamptz'),
    keyword_interval: _ => make_keyword("interval"),

    keyword_geometry: _ => make_keyword("geometry"),
    keyword_geography: _ => make_keyword("geography"),
    keyword_box2d: _ => make_keyword("box2d"),
    keyword_box3d: _ => make_keyword("box3d"),

    keyword_oid: _ => make_keyword("oid"),
    keyword_oids: _ => make_keyword("oids"),
    keyword_name: _ => make_keyword("name"),
    keyword_regclass: _ => make_keyword("regclass"),
    keyword_regnamespace: _ => make_keyword("regnamespace"),
    keyword_regproc: _ => make_keyword("regproc"),
    keyword_regtype: _ => make_keyword("regtype"),

    keyword_array: _ => make_keyword("array"), // not included in _type since it's a constructor literal

    _type: $ => prec.right(
      seq(
        choice(
          $.keyword_boolean,
          $.bit,
          $.binary,
          $.varbinary,
          $.keyword_image,

          $.keyword_smallserial,
          $.keyword_serial,
          $.keyword_bigserial,

          $.tinyint,
          $.smallint,
          $.mediumint,
          $.int,
          $.bigint,
          $.decimal,
          $.numeric,
          $.double,
          $.float,

          $.keyword_money,
          $.keyword_smallmoney,

          $.char,
          $.varchar,
          $.nchar,
          $.nvarchar,
          $.numeric,
          $.keyword_string,
          $.keyword_text,

          $.keyword_uuid,

          $.keyword_json,
          $.keyword_jsonb,
          $.keyword_xml,
          alias($._typed_xml, $.xml),

          $.keyword_bytea,
          $.keyword_inet,

          $.enum,
          $.set_type,

          $.keyword_date,
          $.keyword_datetime,
          alias($._sized_datetime, $.datetime),
          $.datetime2,
          $.datetimeoffset,
          $.keyword_smalldatetime,
          $.time,
          $.timestamp,
          $._timestamptz,
          $._interval_type,

          $._spatial_type,
          $.keyword_box2d,
          $.keyword_box3d,

          $.keyword_oid,
          $.keyword_name,
          $.keyword_regclass,
          $.keyword_regnamespace,
          $.keyword_regproc,
          $.keyword_regtype,

          $._custom_type,
        ),
        optional($.array_size_definition)
      ),
    ),

    _timestamptz: $ => prec.right(1, seq(
      $.keyword_timestamptz,
      optional(wrapped_in_parenthesis(field('size', $._type_size))),
    )),

    _interval_type: $ => prec.right(1, seq(
      $.keyword_interval,
      optional($.interval_fields),
      optional(wrapped_in_parenthesis(field('size', $._type_size))),
    )),

    interval_fields: _ => token(prec(1, new RustRegex(
      '(?i)(year|month|day|hour|minute|second)([ \\t]+to[ \\t]+(month|day|hour|minute|second))?'
    ))),

    // PostGIS
    _spatial_type: $ => prec.right(1, seq(
      choice($.keyword_geometry, $.keyword_geography),
      optional(seq(
        $._open_paren,
        field('shape', $.identifier),
        optional(seq(',', field('srid', alias($._integer, $.literal)))),
        $._close_paren,
      )),
    )),

    _sized_datetime: $ => seq($.keyword_datetime, $._size),

    _typed_xml: $ => seq($.keyword_xml, $._open_paren, $._xml_schema, $._close_paren),

    _xml_schema: $ => seq(optional($._xml_content), field('schema_collection', $.object_reference)),

    _xml_content: _ => make_keyword_choice('content', 'document'),

    _custom_type: $ => prec.right(1, seq(
      field("custom_type", $.object_reference),
      optional(paren_list(
        field('size', choice(
          $._type_size,
          $.keyword_max,
          $.identifier,
          seq($._xml_content, $.object_reference),
        )),
        false,
      )),
    )),

    array_size_definition: $ => prec.left(
      choice(
        seq($.keyword_array, optional($._array_size_definition)),
        repeat1($._array_size_definition),
      ),
    ),

    _array_size_definition: $ => seq(
      choice($._subscript_start, '['),
      optional(field("size", alias($._integer, $.literal))),
      ']'
    ),

    // The shared hidden rules below keep the parse table small.
    _type_size: $ => alias($._natural_number, $.literal),

    _size: $ => wrapped_in_parenthesis(field('size', $._type_size)),

    _size_or_max: $ => wrapped_in_parenthesis(
      field('size', choice($._type_size, $.keyword_max)),
    ),

    _precision: $ => wrapped_in_parenthesis(
      field('precision', choice($._type_size, $.keyword_max)),
    ),

    _precision_and_scale: $ => wrapped_in_parenthesis(seq(
      field('precision', $._type_size),
      optional(seq(',', field('scale', $._type_size))),
    )),

    _sign: $ => prec.right(choice(
      seq($.keyword_unsigned, optional($.keyword_zerofill)),
      alias($.keyword_zerofill, $.keyword_zerofill),
    )),

    _integer_suffix: $ => prec.right(choice(seq($._size, optional($._sign)), $._sign)),

    _float_suffix: $ => prec.right(choice(seq($._precision_and_scale, optional($._sign)), $._sign)),

    tinyint: $ => number_type($, $.keyword_tinyint, $._integer_suffix),
    smallint: $ => number_type($, $.keyword_smallint, $._integer_suffix),
    mediumint: $ => number_type($, $.keyword_mediumint, $._integer_suffix),
    int: $ => number_type($, $.keyword_int, $._integer_suffix),
    bigint: $ => number_type($, $.keyword_bigint, $._integer_suffix),

    bit: $ => prec.right(1, seq($.keyword_bit, optional($.keyword_varying), optional($._precision))),
    binary: $ => prec.right(1, seq($.keyword_binary, optional($._precision))),
    varbinary: $ => prec.right(1, seq($.keyword_varbinary, optional($._precision))),

    // TODO: should qualify against /\\b(0?[1-9]|[1-4][0-9]|5[0-4])\\b/g
    float: $ => number_type($, $.keyword_float, $._float_suffix),

    double: $ => choice(
      make_keyword("float8"),
      number_type($, choice(
        seq($.keyword_double, optional($.keyword_precision)),
        $.keyword_real,
      ), $._float_suffix),
    ),

    decimal: $ => prec.right(1, seq($.keyword_decimal, optional($._precision_and_scale))),
    numeric: $ => prec.right(1, seq($.keyword_numeric, optional($._precision_and_scale))),
    char: $ => prec.right(1, seq($.keyword_char, optional($._size))),
    varchar: $ => prec.right(1, seq($.keyword_varchar, optional($._size_or_max))),
    nchar: $ => prec.right(1, seq($.keyword_nchar, optional($._size))),
    nvarchar: $ => prec.right(1, seq($.keyword_nvarchar, optional($._size_or_max))),

    _include_time_zone: $ => seq(
      choice($.keyword_with, $.keyword_without),
      $.keyword_time,
      $.keyword_zone,
    ),
    datetimeoffset: $ => prec.right(1, seq($.keyword_datetimeoffset, optional($._size))),
    datetime2: $ => prec.right(1, seq($.keyword_datetime2, optional($._size))),
    time: $ => seq(
      prec.right(1, seq($.keyword_time, optional($._size))),
      optional($._include_time_zone),
    ),
    timestamp: $ => seq(
      prec.right(1, seq($.keyword_timestamp, optional($._size))),
      optional($._include_time_zone),
    ),
    timestamptz: $ => prec.right(1, seq($.keyword_timestamptz, optional($._size))),

    // MySQL
    set_type: $ => seq(
      $.keyword_set,
      paren_list(field('value', alias($._literal_string, $.literal)), true),
    ),

    enum: $ => seq(
      $.keyword_enum,
      paren_list(field("value", alias($._literal_string, $.literal)), true)
    ),

    _nested_array: $ => seq(
      token(prec(3, '[')),
      comma_list(choice($._expression, $._nested_array)),
      ']',
    ),

    array: $ => seq(
      $.keyword_array,
      choice(
        seq(
          "[",
          comma_list(choice($._expression, $._nested_array)),
          "]"
        ),
        seq(
          $._open_paren,
          choice($._dml_read, $._values_query),
          $._close_paren,
        )
      )
    ),

    comment: _ => /--.*/,

    transaction: $ => prec.right(1, seq(
      $.keyword_begin,
      choice(
        seq(
          ';',
          optional(statement_list($._block_item, $._item_start)),
          choice($._commit, $._rollback),
        ),
        seq(
          choice($.keyword_transaction, $.keyword_tran),
          optional($.identifier),
          $._statement_end,
          repeat(choice($._block_item, $.go_statement, ';')),
          choice($._commit, $._rollback, $._script_end),
        ),
      ),
    )),

    _commit: $ => prec(1, seq(
      $.keyword_commit,
      optional(choice($.keyword_transaction, $.keyword_tran, $.keyword_work)),
      optional($.identifier),
      optional($.storage_parameters),
    )),

    _rollback: $ => prec(1, seq(
      $.keyword_rollback,
      optional(choice($.keyword_transaction, $.keyword_tran, $.keyword_work)),
    )),

    block: $ => $._begin_end,

    _begin_end: $ => seq(
      $.keyword_begin,
      optional(';'),
      optional(statement_list($._block_item, $._item_start)),
      $.keyword_end,
    ),

    _block_item: $ => seq(
      choice($._simple_block_item, $.begin_end_block),
      $._statement_end,
    ),

    _simple_block_item: $ => choice(
      $.statement,
      $.var_declarations,
      $.declare_handler_statement,
      $.if_statement,
      alias($._mysql_if, $.if_statement),
      alias($._mysql_while, $.while_statement),
      alias($._mysql_loop, $.loop_statement),
      alias($._mysql_case, $.case_statement),
      $.repeat_statement,
      $.leave_statement,
      $.return_statement,
    ),

    _mysql_if: $ => seq(
      $.keyword_if,
      field('condition', $._expression),
      $.keyword_then,
      statement_list($._block_item, $._item_start),
      repeat(alias($._mysql_elseif, $.elsif_clause)),
      optional(alias($._mysql_else, $.else_clause)),
      $.keyword_end,
      $.keyword_if,
    ),

    _mysql_elseif: $ => seq(
      $.keyword_elseif,
      field('condition', $._expression),
      $.keyword_then,
      statement_list($._block_item, $._item_start),
    ),

    _mysql_else: $ => seq($.keyword_else, statement_list($._block_item, $._item_start)),

    _mysql_while: $ => prec.right(seq(
      optional($._mysql_label),
      $.keyword_while,
      field('condition', $._expression),
      $.keyword_do,
      statement_list($._block_item, $._item_start),
      $.keyword_end,
      $.keyword_while,
      optional(field('end_label', $.identifier)),
    )),

    _mysql_loop: $ => prec.right(seq(
      optional($._mysql_label),
      $.keyword_loop,
      statement_list($._block_item, $._item_start),
      $.keyword_end,
      $.keyword_loop,
      optional(field('end_label', $.identifier)),
    )),

    repeat_statement: $ => prec.right(seq(
      optional($._mysql_label),
      $.keyword_repeat,
      statement_list($._block_item, $._item_start),
      $.keyword_until,
      field('condition', $._expression),
      $.keyword_end,
      $.keyword_repeat,
      optional(field('end_label', $.identifier)),
    )),

    _mysql_case: $ => seq(
      $.keyword_case,
      optional(field('value', $._expression)),
      repeat1(alias($._mysql_when, $.when_clause)),
      optional(alias($._mysql_else, $.else_clause)),
      $.keyword_end,
      $.keyword_case,
    ),

    _mysql_when: $ => seq(
      $.keyword_when,
      field('condition', $._expression),
      $.keyword_then,
      statement_list($._block_item, $._item_start),
    ),

    _mysql_label: $ => seq(field('label', $.identifier), ':'),

    leave_statement: $ => seq(
      choice($.keyword_leave, $.keyword_iterate),
      field('label', $.identifier),
    ),

    // PL/pgSQL and MySQL: the target at the end of `SELECT a FROM t INTO x`.
    // The scanner ends the query before `INTO`.
    _trailing_into: $ => seq(
      $.keyword_into,
      choice(
        seq(optional($.keyword_strict), alias($._variable_targets, $.select_expression)),
        seq($._export_format, $._statement_text),
      ),
    ),

    _export_format: _ => make_keyword_choice('outfile', 'dumpfile'),

    _variable_targets: $ => comma_list(alias($._variable_target, $.term), true),

    _variable_target: $ => field('value', alias($._qualified_field, $.field)),

    statement: $ => choice(
      $._explained_statement,
      // Outside `EXPLAIN`, where `ANALYZE` is an option.
      $.analyze_statement,
      $._trailing_into,
    ),

    _explained_statement: $ => seq(
      optional(seq(
        $.keyword_explain,
        choice(
          seq(optional($.keyword_analyze), optional($.keyword_verbose)),
          paren_list($._explain_option, true),
          seq($.keyword_query, $.keyword_plan),
        ),
      )),
      choice(
        $._ddl_statement,
        seq($._dml_write, optional($.query_hint_clause)),
        seq(optional_parenthesis($._dml_read), optional($.query_hint_clause)),
        $.while_statement,
        $.execute_statement,
        $.execute_as_statement,
        $.revert_statement,
        $.checkpoint_statement,
        $.reconfigure_statement,
        $.tsql_transaction_action,
        $.try_catch_statement,
        $.print_statement,
        $.throw_statement,
        $.raiserror_statement,
        $.waitfor_statement,
        $.break_statement,
        $.continue_statement,
        $.use_statement,
        $.pragma_statement,
        $.attach_statement,
        $.detach_statement,
        $.declare_cursor_statement,
        $.open_cursor_statement,
        $.fetch_cursor_statement,
        $.close_cursor_statement,
        $.deallocate_cursor_statement,
        $.goto_statement,
        $.label_statement,
        $.call_statement,
        $.lock_statement,
        $.unlock_statement,
        $._values_query,
        $.cluster_statement,
        $.reindex_statement,
        $.update_statistics_statement,
        $.dbcc_statement,
        $.kill_statement,
        $.bulk_insert_statement,
        $.load_data_statement,
        $.do_statement,
      ),
    ),

    _explain_option: $ => seq(
      choice($.keyword_analyze, $.keyword_verbose, $.keyword_format, field('option', $.identifier)),
      optional(choice(
        $.keyword_true,
        $.keyword_false,
        $.keyword_on,
        $.keyword_off,
        $.keyword_json,
        $.keyword_xml,
        $.keyword_text,
        field('value', $.identifier),
      )),
    ),

    _cursor_option: $ => choice(
      alias($._identifier, $.cursor_option),
      alias($.keyword_scroll, $.cursor_option),
      alias($.keyword_insensitive, $.cursor_option),
    ),

    declare_cursor_statement: $ => seq(
      $.keyword_declare,
      field('name', $.identifier),
      optional(alias($.keyword_insensitive, $.cursor_option)),
      optional(seq(optional($.keyword_no), alias($.keyword_scroll, $.cursor_option))),
      $.keyword_cursor,
      optional(seq(
        repeat($._cursor_option),
        $.keyword_for,
        field('query', alias($.create_query, $.cursor_query)),
      )),
    ),

    _cursor_name: $ => seq(optional($.keyword_global), field('name', $.identifier)),

    open_cursor_statement: $ => prec.right(seq(
      $.keyword_open,
      $._cursor_name,
      // PL/pgSQL
      optional(choice(
        paren_list(field('argument', $._expression), true),
        seq(
          $.keyword_for,
          choice(
            field('query', alias($.create_query, $.cursor_query)),
            field('query', alias($._plpgsql_execute, $.execute_statement)),
          ),
        ),
      )),
    )),

    close_cursor_statement: $ => seq($.keyword_close, choice($.keyword_all, $._cursor_name)),

    deallocate_cursor_statement: $ => seq($.keyword_deallocate, $._cursor_name),

    fetch_cursor_statement: $ => seq(
      $.keyword_fetch,
      optional(seq(
        optional(choice(
          $.keyword_next,
          $.keyword_prior,
          $.keyword_first,
          $.keyword_last,
          seq(choice($.keyword_absolute, $.keyword_relative), $._expression),
          seq(
            choice($.keyword_forward, $.keyword_backward),
            optional(choice($.keyword_all, alias($._integer, $.literal))),
          ),
          $.keyword_all,
          alias($._integer, $.literal),
        )),
        choice($.keyword_from, $.keyword_in),
      )),
      $._cursor_name,
      optional(choice(
        seq($.keyword_into, comma_list(field('target', $.identifier), true)),
        $._into_clause,
      )),
    ),

    goto_statement: $ => seq($.keyword_goto, field('label', $.identifier)),

    label_statement: $ => seq(field('label', $.identifier), ':'),

    // SQLite
    attach_statement: $ => seq(
      $.keyword_attach,
      optional($.keyword_database),
      $._expression,
      $.keyword_as,
      field('schema', $.identifier),
    ),

    // SQLite
    detach_statement: $ => seq(
      $.keyword_detach,
      optional($.keyword_database),
      field('schema', $.identifier),
    ),

    use_statement: $ => seq($.keyword_use, field('database', $.identifier)),

    break_statement: $ => $.keyword_break,

    continue_statement: $ => $.keyword_continue,

    waitfor_statement: $ => seq(
      $.keyword_waitfor,
      choice($.keyword_delay, $.keyword_time),
      field('duration', $._expression),
    ),

    raiserror_statement: $ => prec.right(seq(
      $.keyword_raiserror,
      paren_list(field('argument', $._expression), true),
      optional(seq($.keyword_with, comma_list($.tsql_option_name, true))),
    )),

    // SQLite
    pragma_statement: $ => prec.right(seq(
      $.keyword_pragma,
      $.object_reference,
      optional(choice(
        seq('=', $._pragma_value),
        wrapped_in_parenthesis($._pragma_value),
      )),
    )),

    _pragma_value: $ => field('value', choice(
      $.literal,
      $.identifier,
      $.keyword_on,
      $.keyword_off,
    )),

    query_hint_clause: $ => seq(
      $.keyword_option,
      paren_list($.query_hint, true),
    ),

    query_hint: $ => repeat1(choice(
      $._identifier,
      alias($._natural_number, $.literal),
      paren_list($._expression, true),
    )),

    // T-SQL EXEC/EXECUTE procedure_name [args...]
    execute_statement: $ => prec.left(seq(
      choice($.keyword_execute, $.keyword_exec),
      choice(
        seq(
          optional(seq(field('return_status', $.identifier), '=')),
          $.object_reference,
          optional(comma_list($._execute_argument, true)),
          optional(seq($.keyword_with, field('option', $.identifier))),
        ),
        seq(
          field('command', $.parenthesized_expression),
          optional(seq($.keyword_at, field('server', $.identifier))),
        ),
      ),
    )),

    execute_as_statement: $ => seq(
      choice($.keyword_execute, $.keyword_exec),
      $.keyword_as,
      choice(
        $.keyword_caller,
        $.keyword_self,
        $.keyword_owner,
        seq(choice($.keyword_user, $.keyword_login), '=', field('principal', $._expression)),
      ),
    ),

    revert_statement: $ => $.keyword_revert,

    checkpoint_statement: $ => seq(
      $.keyword_checkpoint,
      optional(field('duration', alias($._natural_number, $.literal))),
    ),

    reconfigure_statement: $ => seq(
      $.keyword_reconfigure,
      optional(seq($.keyword_with, $.keyword_override)),
    ),

    _execute_argument: $ => seq(
      field('parameter', choice($._expression, $.keyword_default)),
      optional(choice($.keyword_output, $.keyword_out)),
    ),

    tsql_transaction_action: $ => choice(
      seq(
        $.keyword_begin,
        choice($.keyword_transaction, $.keyword_tran),
        optional($.identifier),
      ),
      seq(
        choice($.keyword_commit, $.keyword_rollback),
        optional(choice($.keyword_transaction, $.keyword_tran, $.keyword_work)),
        optional($.identifier),
        optional($.storage_parameters),
      ),
      seq(
        $.keyword_save,
        choice($.keyword_transaction, $.keyword_tran),
        $.identifier,
      ),
      seq($.keyword_savepoint, $.identifier),
      seq($.keyword_release, optional($.keyword_savepoint), $.identifier),
      seq(
        $.keyword_rollback,
        optional(choice($.keyword_transaction, $.keyword_work)),
        $.keyword_to,
        optional($.keyword_savepoint),
        $.identifier,
      ),
      seq($.keyword_start, $.keyword_transaction, optional($._transaction_mode)),
      seq(
        $.keyword_begin,
        choice($.keyword_deferred, $.keyword_immediate, $.keyword_exclusive),
        optional($.keyword_transaction),
      ),
      seq($.keyword_begin, $.keyword_work),
      seq($.keyword_begin, $._transaction_mode),
    ),

    try_catch_statement: $ => seq(
      $.keyword_begin,
      $.keyword_try,
      optional(';'),
      optional(statement_list($._block_item, $._item_start)),
      $.keyword_end,
      $.keyword_try,
      $.keyword_begin,
      $.keyword_catch,
      optional(';'),
      optional(statement_list($._block_item, $._item_start)),
      $.keyword_end,
      $.keyword_catch,
    ),

    print_statement: $ => seq($.keyword_print, $._expression),

    return_statement: $ => prec.right(1, seq($.keyword_return, optional($._expression))),

    if_statement: $ => prec.right(seq(
      $.keyword_if,
      field('condition', $._expression),
      field('consequence', choice($._simple_block_item, $.begin_end_block)),
      $._statement_end,
      optional(seq(
        $._else_separator,
        optional(';'),
        $.keyword_else,
        field('alternative', choice($._simple_block_item, $.begin_end_block)),
      )),
    )),

    begin_end_block: $ => $._begin_end,

    declare_statement: $ => seq(
      $.keyword_declare,
      comma_list($._declared_variable, true),
    ),

    _declared_variable: $ => seq(
      field('parameter', $.identifier),
      // MySQL: DECLARE a, b INT
      repeat(seq(',', field('parameter', $.identifier))),
      optional($.keyword_as),
      choice(
        field('type', $._type),
        seq($.keyword_table, $.column_definitions),
      ),
      optional(seq(
        choice('=', $.keyword_default),
        field('initializer', $._expression),
      )),
    ),

    throw_statement: $ => choice(
      seq(
        $.keyword_throw,
        field('error_number', choice($.literal, $.identifier)),
        ',',
        field('message', choice($.literal, $.identifier)),
        ',',
        field('state', choice($.literal, $.identifier)),
      ),
      $.keyword_throw,
    ),

    while_statement: $ => prec.left(seq(
      $.keyword_while,
      optional_parenthesis($._expression),
      choice(
        $.statement,
        $.if_statement,
        $._begin_end,
      ),
    )),

    var_declarations: $ => seq(
      $.keyword_declare,
      comma_list($.var_declaration, true),
    ),

    // MySQL
    declare_handler_statement: $ => seq(
      $.keyword_declare,
      choice($.keyword_continue, $.keyword_exit),
      $.keyword_handler,
      $.keyword_for,
      comma_list($.handler_condition, true),
      field('action', choice($._simple_block_item, $.begin_end_block)),
    ),

    handler_condition: $ => choice(
      seq($.keyword_not, $.identifier),
      seq($.identifier, optional(alias($._single_quote_string, $.literal))),
      alias($._natural_number, $.literal),
    ),

    var_declaration: $ => seq(
      $.identifier,
      // MySQL: DECLARE a, b INT
      repeat(seq(',', $.identifier)),
      optional($.keyword_as),
      choice($._type, seq($.keyword_table, $.column_definitions)),
      optional(
        seq(
          choice($.keyword_default, '='),
          $._expression,
        ),
      ),
    ),

    _ddl_statement: $ => choice(
      $._create_statement,
      $._alter_statement,
      $._drop_statement,
      $._rename_statement,
      $._optimize_statement,
      $.comment_statement,
      $.refresh_statement,
      $.set_statement,
      $.permission_statement,
      $.reset_statement,
      $.toggle_trigger_statement,
      $.raw_statement,
    ),

    _cte: $ => seq(
        $.keyword_with,
        choice(
          seq(optional($.keyword_recursive), comma_list($.cte, true)),
          seq($._xml_namespaces, repeat(seq(',', $.cte))),
        ),
    ),

    _dml_write: $ => seq(
      seq(
        optional(
          $._cte,
        ),
        choice(
          $._delete_statement,
          $._insert_statement,
          $._update_statement,
          $._truncate_statement,
          $._copy_statement,
          $.merge_statement,
          $._merge_statement,
        ),
      ),
    ),

    _table_query: $ => seq($.keyword_table, $.object_reference),

    _dml_read: $ => seq(
      optional(optional_parenthesis($._cte)),
      optional_parenthesis(
        choice(
          $._select_statement,
          $.set_operation,
          $._show_statement,
          // PostgreSQL: TABLE t
          $._table_query,
          $._unload_statement,
        ),
      ),
    ),

    // athena
    _unload_statement: $ => seq(
      $.keyword_unload,
      wrapped_in_parenthesis($._select_statement),
      $.keyword_to,
      $._single_quote_string,
      $.storage_parameters,
    ),

    _show_statement: $ => seq(
      $.keyword_show,
      choice(
        $._show_create,
        $.keyword_all, // Postgres
        seq(
          $.object_reference, // Postgres
          optional(seq($.keyword_from, $.object_reference)), // MySQL
        ),
        $._show_tables // trino/presto
      ),
    ),

    _show_tables: $ => seq(
      $.keyword_tables,
      optional(seq($.keyword_from, $._qualified_field)),
      optional(seq($.keyword_like, $._expression))
    ),

    _show_create: $ => seq(
      $.keyword_create,
      choice(
        // Trino/Presto/MySQL
        $.keyword_schema,
        $.keyword_table,
        seq(optional($.keyword_materialized), $.keyword_view),
        // MySQL
        $.keyword_user,
        $.keyword_trigger,
        $.keyword_procedure,
        $.keyword_function,
        $.keyword_event,
      ),
      $.object_reference
    ),

    // T-SQL
    _xml_namespaces: $ => prec.right(seq(
      $.keyword_xmlnamespaces,
      paren_list(choice(
        seq(alias($._literal_string, $.literal), $.keyword_as, $.identifier),
        seq($.keyword_default, alias($._literal_string, $.literal)),
      ), true),
    )),

    cte: $ => prec.right(seq(
      $.identifier,
      optional(paren_list(field("argument", $.identifier))),
      $.keyword_as,
      optional(
        seq(
          optional($.keyword_not),
          $.keyword_materialized,
        ),
      ),
      $._open_paren,
      alias(choice($._dml_read, $._dml_write, $.values), $.statement),
      $._statement_end,
      $._close_paren,
    )),

    _set_operand: $ => choice($._select_statement, $._table_query, $.values),

    set_operation: $ => prec.right(seq(
      $._set_operand,
      repeat1(
        seq(
          field(
            "operation",
            choice(
              seq($.keyword_union, optional($.keyword_all)),
              $.keyword_except,
              $.keyword_intersect,
            ),
          ),
          choice($._set_operand, $._values_subquery),
        ),
      ),
      optional($._from_ordering),
    )),

    _empty_select: $ => $.keyword_select,

    _into_target: $ => prec.right(seq(
      $.keyword_into,
      optional($.keyword_strict),
      choice(
        $.select_expression,
        seq(
          choice(
            seq(choice($._temporary, $.keyword_unlogged), optional($.keyword_table)),
            $.keyword_table,
          ),
          alias($._new_table_target, $.select_expression),
        ),
        alias($._temporary_word_target, $.select_expression),
      ),
    )),

    // A variable named `temp`
    _new_table_target: $ => alias($._new_table_term, $.term),

    _new_table_term: $ => field('value', alias($._qualified_field, $.field)),

    _temporary_word_target: $ => alias($._temporary_word_term, $.term),

    _temporary_word_term: $ => field('value', alias($._temporary_word, $.field)),

    _temporary_word: $ => field('name', choice(
      alias($.keyword_temp, $.identifier),
      alias($.keyword_temporary, $.identifier),
    )),

    _select_statement: $ => optional_parenthesis(choice(
      // PostgreSQL: SELECT FROM t
      seq(alias($._empty_select, $.select), $.from),
      seq(
        $.select,
        optional(choice($._into_target, $._into_clause)),
        optional(choice(
          $.from,
          seq($.where, optional($._from_grouping)),
          $._from_grouping,
        )),
      ),
    )),

    // PostgreSQL
    refresh_statement: $ => seq(
      $.keyword_refresh,
      $.keyword_materialized,
      $.keyword_view,
      optional($.keyword_concurrently),
      $.object_reference,
      optional(seq($.keyword_with, optional($.keyword_no), $.keyword_data)),
    ),

    // Statements that the grammar accepts without a structure of their own.
    raw_statement: $ => prec.right(seq(
      choice(
        seq(
          $.keyword_create,
          optional($._or_replace),
          $._raw_object,
        ),
        seq(
          choice($.keyword_alter, $.keyword_drop),
          choice($._raw_object, $.keyword_login, $.keyword_authorization, $.keyword_owned, $.keyword_event),
        ),
        seq($.keyword_drop, $.keyword_policy),
        seq($.keyword_alter, $.keyword_database, $.identifier, choice($.keyword_add, $.keyword_modify, $._raw_remove)),
        seq($.keyword_show, $._show_topic),
        seq($.keyword_check, $.keyword_table),
        seq($.keyword_security, $._raw_label),
        $._raw_statement_word,
        $._raw_statement_phrase,
      ),
      optional($._statement_text),
    )),

    _symmetry: _ => make_keyword_choice('symmetric', 'asymmetric'),

    _raw_object: $ => choice(
      $._raw_object_kind,
      $._symmetry,
      $.keyword_operator,
      $.keyword_server,
      $.keyword_cast,
      $.keyword_language,
      $.keyword_tablespace,
      $.keyword_partition,
      seq($.keyword_event, choice($.keyword_trigger, $.keyword_session, $._raw_object_kind)),
      seq($.keyword_foreign, $.keyword_data),
      seq($.keyword_external, choice($.keyword_data, $.keyword_language, $._raw_external_kind)),
      seq($.keyword_user, $.keyword_mapping),
      seq($.keyword_security, $.keyword_policy),
    ),

    _raw_external_kind: _ => make_keyword_choice('file', 'library', 'model'),

    _raw_remove: _ => make_keyword('remove'),

    _raw_label: _ => make_keyword('label'),

    _raw_object_kind: _ => make_keyword_choice(
      'aggregate', 'collation', 'rule', 'publication', 'subscription', 'conversion', 'certificate', 'assembly', 'credential', 'endpoint', 'queue', 'service', 'contract', 'master', 'availability', 'workload', 'resource', 'transform', 'access', 'notification',
    ),

    _raw_statement_word: _ => make_keyword_choice(
      'listen', 'unlisten', 'notify', 'discard', 'reassign', 'describe', 'prepare', 'flush',
      'import', 'move', 'backup', 'restore', 'send', 'receive', 'setuser', 'shutdown', 'readtext',
      'writetext', 'updatetext', 'purge', 'signal', 'resignal',
    ),

    _raw_statement_phrase: $ => choice(
      seq($.keyword_begin, choice($.keyword_dialog, $.keyword_conversation)),
      seq(choice($.keyword_open, $.keyword_close), optional($.keyword_all), choice($._symmetry, $._raw_object_kind)),
      seq($.keyword_waitfor, $._open_paren),
      seq(choice($.keyword_commit, $.keyword_rollback), $.keyword_prepared),
      seq($.keyword_add, $.keyword_signature),
    ),

    _show_topic: $ => choice(
      make_keyword_choice(
        'engine', 'engines', 'grants', 'processlist', 'variables', 'status', 'warnings', 'errors',
        'plugins', 'collation', 'master', 'slave', 'replica', 'profile', 'profiles', 'triggers',
      ),
      $.keyword_full,
      $.keyword_global,
      $.keyword_session,
      $.keyword_storage,
      $.keyword_binary,
      $.keyword_character,
      seq($.keyword_time, $.keyword_zone),
      seq($.keyword_create, $.keyword_database),
    ),

    comment_statement: $ => seq(
      $.keyword_comment,
      $.keyword_on,
      choice(
        seq(
          $._comment_target,
          $.keyword_is,
          choice(
            $.keyword_null,
            alias($._literal_string, $.literal),
          ),
        ),
        seq(
          choice(
            $._raw_object_kind,
            $.keyword_operator,
            $.keyword_server,
            $.keyword_language,
            $.keyword_event,
            seq($.keyword_foreign, $.keyword_data),
          ),
          $._statement_text,
        ),
      ),
    ),

    _argmode: $ => choice(
      $.keyword_in,
      $.keyword_out,
      $.keyword_inout,
      $.keyword_variadic,
      seq($.keyword_in, $.keyword_out),
    ),

    // A name that is also a type, such as `name text`
    _type_word_name: $ => choice(
      alias($.keyword_name, $.identifier),
      alias($.keyword_date, $.identifier),
      alias($.keyword_text, $.identifier),
      alias($.keyword_json, $.identifier),
      alias($.keyword_xml, $.identifier),
      alias($.keyword_uuid, $.identifier),
      alias($.keyword_image, $.identifier),
      alias($.keyword_string, $.identifier),
      alias($.keyword_time, $.identifier),
      alias($.keyword_timestamp, $.identifier),
      alias($.keyword_money, $.identifier),
    ),

    function_argument: $ => seq(
      optional($._argmode),
      optional(choice($.identifier, $._type_word_name)),
      $._plpgsql_type,
      optional(
        seq(
          choice($.keyword_default, '='),
          choice($.literal, alias($.implicit_cast, $.cast)),
        ),
      ),
      optional(choice($.keyword_output, $.keyword_out, $.keyword_readonly)),
    ),

    function_arguments: $ => paren_list(
      $.function_argument,
      false,
    ),

    _comment_target: $ => choice(
      // TODO: access method
      $.cast,
      seq($.keyword_column, alias($._qualified_field, $.object_reference)),
      seq(
        choice($.keyword_constraint, $.keyword_policy),
        $.identifier,
        $.keyword_on,
        optional($.keyword_domain),
        $.object_reference,
      ),
      seq($.keyword_database, $.identifier),
      seq($.keyword_domain, $.object_reference),
      seq($.keyword_extension, $.object_reference),
      // TODO: foreign table
      seq($.keyword_function, $.object_reference, optional($.function_arguments)),
      seq($.keyword_index, $.object_reference),
      // TODO: large object
      seq($.keyword_materialized, $.keyword_view, $.object_reference),
      seq($.keyword_procedure, $.object_reference),
      seq($.keyword_role, $.identifier),
      // TODO: routine
      seq($.keyword_schema, $.identifier),
      seq($.keyword_sequence, $.object_reference),
      // TODO: statistics
      seq($.keyword_table, $.object_reference),
      seq($.keyword_tablespace, $.identifier),
      // TODO: text search (configuration|dictionary|parser|template)
      seq($.keyword_trigger, $.identifier, $.keyword_on, $.object_reference),
      seq($.keyword_type, $.identifier),
      seq($.keyword_view, $.object_reference),
    ),

    select: $ => seq(
      $.keyword_select,
      seq(
        optional(seq(
          $.keyword_distinct,
          // PostgreSQL
          optional(seq($.keyword_on, paren_list($._expression, true))),
        )),
        optional($.top_clause),
        // PL/pgSQL: SELECT INTO target expression
        optional(seq(
          $.keyword_into,
          optional($.keyword_strict),
          comma_list(field('target', alias($._qualified_field, $.field)), true),
        )),
        $.select_expression,
      ),
    ),

    top_clause: $ => seq(
      $.keyword_top,
      choice($.literal, $.parenthesized_expression),
      optional($.keyword_percent),
      optional(seq($.keyword_with, $.keyword_ties)),
    ),

    select_expression: $ => seq(
      $.term,
      repeat(
        seq(
          ',',
          $.term,
        ),
      ),
    ),

    term: $ => seq(
      choice(
        field(
          'value',
          choice(
            $.all_fields,
            $._expression,
          ),
        ),
        $._compound_variable_assignment,
      ),
      optional(choice(
        $._alias,
        seq(optional($.keyword_as), field('alias', alias($.keyword_modulo, $.identifier))),
        seq($.keyword_as, field('alias', alias($.keyword_ignore, $.identifier))),
        seq($.keyword_as, field('alias', alias($._single_quote_string, $.literal))),
      )),
    ),

    _compound_variable_assignment: $ => prec.left('compound_assignment', seq(
      field('left', $.identifier),
      field('operator', $.tsql_compound_assignment_operator),
      field('value', $._expression),
    )),

    _partition_range: $ => seq(
      alias($._natural_number, $.literal),
      optional(seq($.keyword_to, alias($._natural_number, $.literal))),
    ),

    _truncate_statement: $ => seq(
      $.keyword_truncate,
      optional($.keyword_table),
      optional($.keyword_only),
      comma_list($.object_reference, true),
      optional(seq($.keyword_restart, $.keyword_identity)),
      optional($._drop_behavior),
      // T-SQL
      optional(seq(
        $.keyword_with,
        wrapped_in_parenthesis(seq($.keyword_partitions, paren_list($._partition_range, true))),
      )),
    ),

    _delete_statement: $ => seq(
      $.delete,
      choice(
        alias($._delete_from, $.from),
        alias($._delete_from_target, $.from),
        seq(
          comma_list(field('target', $.object_reference), true),
          optional($.tsql_output_clause),
          $.from,
        ),
      ),
      optional($.returning),
    ),

    _delete_using: $ => seq(
      $.keyword_using,
      comma_list($._from_item, true),
      repeat($.join),
    ),

    _delete_from_target: $ => prec.right(seq(
      $.object_reference,
      optional($.table_hint),
      optional($.tsql_output_clause),
      optional($.where),
    )),

    _delete_from: $ => prec.right(seq(
      $.keyword_from,
      optional(
        $.keyword_only,
      ),
      $.object_reference,
      optional($._alias),
      optional($.table_hint),
      optional($.tsql_output_clause),
      choice(
        seq(
          optional($._delete_using),
          optional($.where),
          optional($.order_by),
          optional($.limit),
        ),
        $.from,
      ),
    )),

    _quick: _ => make_keyword_choice('quick'),

    delete: $ => seq(
      $.keyword_delete,
      // MySQL
      repeat(choice($.keyword_low_priority, $._quick, $.keyword_ignore)),
      optional($.top_clause),
      optional($.index_hint),
    ),

    _create_statement: $ => seq(
      choice(
        $.create_table,
        $.create_virtual_table,
        $.create_view,
        $.create_materialized_view,
        $.create_index,
        $.create_function,
        $.create_procedure,
        $.create_type,
        $.create_database,
        $.create_role,
        $.create_sequence,
        $.create_extension,
        $.create_trigger,
        $.create_event,
        alias($._create_tsql_trigger, $.create_trigger),
        $.create_policy,
        $.create_schema,
        $.create_domain,
        $.create_synonym,
        $.create_login,
        $.create_statistics,
      ),
    ),

    _table_settings: $ => choice(
      $.filegroup_clause,
      $.table_partition,
      $.stored_as,
      $.storage_location,
      $.table_sort,
      $.row_format,
      seq(
        $.keyword_tblproperties,
        paren_list($.table_option, true),
      ),
      seq($.keyword_without, choice($.keyword_oids, $.keyword_rowid)),
      $.keyword_strict,
      seq(',', choice($.keyword_strict, seq($.keyword_without, $.keyword_rowid), $.table_option)),
      $.storage_parameters,
      $.tablespace,
      seq($.keyword_inherits, paren_list($.object_reference, true)),
      seq(
        $.keyword_on,
        $.keyword_commit,
        choice(
          seq(choice($.keyword_preserve, $.keyword_delete), $.keyword_rows),
          $.keyword_drop,
        ),
      ),
      // PostgreSQL foreign tables
      seq($.keyword_server, field('server', $.identifier)),
      seq(
        $.keyword_options,
        paren_list(seq($.identifier, alias($._literal_string, $.literal)), true),
      ),
      $.table_option,
    ),

    filegroup_clause: $ => prec.right(seq(
      choice($.keyword_on, $.keyword_textimage_on),
      field('name', $.identifier),
      optional(paren_list($.identifier, true)),
    )),

    storage_parameters: $ => seq(
      $.keyword_with,
      paren_list($._storage_parameter, true),
    ),

    _storage_parameter: $ => seq(
      field('name', $.identifier),
      optional(seq(
        '=',
        field('value', choice(
          seq($.literal, optional(field('unit', $.identifier))),
          $.array,
          seq(
            $.keyword_on,
            optional(seq($._open_paren, comma_list($._storage_parameter, true), $._close_paren)),
          ),
          $.keyword_off,
          seq(
            $.object_reference,
            optional(seq(
              $.keyword_on,
              $.keyword_partitions,
              paren_list($._partition_range, true),
            )),
          ),
          seq($._open_paren, comma_list($._storage_parameter, true), $._close_paren),
        )),
      )),
    ),

    // left precedence because 'quoted' table options otherwise conflict with
    // `create function` string bodies; if you remove this precedence you will
    // have to also disable the `_literal_string` choice for the `name` field
    // in =-assigned `table_option`s
    // SQLite
    create_virtual_table: $ => seq(
      $.keyword_create,
      $.keyword_virtual,
      $.keyword_table,
      optional($._if_not_exists),
      $.object_reference,
      $.keyword_using,
      field('module', $.identifier),
      optional(paren_list($.module_argument, false)),
    ),

    module_argument: $ => seq(
      repeat1(choice($.identifier, $._module_type_size)),
      optional(seq('=', field('value', choice($.identifier, $.literal)))),
    ),

    _module_type_size: $ => choice(
      paren_list(alias($._natural_number, $.literal), true),
      seq('[', alias($._natural_number, $.literal), ']'),
    ),

    _partition_bound: $ => choice(
      $.keyword_default,
      seq(
        $.keyword_for,
        $.keyword_values,
        choice(
          seq($.keyword_in, $.list),
          seq($.keyword_from, $.list, $.keyword_to, $.list),
          seq(
            $.keyword_with,
            $._open_paren,
            $.keyword_modulus,
            alias($._natural_number, $.literal),
            ',',
            $.keyword_remainder,
            alias($._natural_number, $.literal),
            $._close_paren,
          ),
        ),
      ),
    ),

    create_table: $ => prec.right(
      seq(
        $.keyword_create,
        optional($._or_replace),
        optional(
          choice(
            $._temporary,
            $.keyword_unlogged,
            $.keyword_external,
            $.keyword_foreign,
          )
        ),
        $.keyword_table,
        optional($._if_not_exists),
        $.object_reference,
        choice(
          seq(
            $.column_definitions,
            repeat($._table_settings),
            optional(
              seq(
                $.keyword_as,
                $._select_statement,
              ),
            )
          ),
          seq(
            repeat($._table_settings),
            choice(
              seq($.keyword_as, $.create_query, optional($._with_data)),
              // MySQL
              alias(choice($._select_statement, $.set_operation), $.create_query),
            ),
          ),
          // MySQL
          seq($.keyword_like, field('template', $.object_reference)),
          // PostgreSQL
          seq(
            $.keyword_of,
            field('custom_type', $.object_reference),
            optional($.column_definitions),
            repeat($._table_settings),
          ),
          seq(
            $.keyword_partition,
            $.keyword_of,
            field('parent', $.object_reference),
            optional($.column_definitions),
            $._partition_bound,
            repeat($._table_settings),
          ),
        ),
      ),
    ),

    reset_statement: $ => seq(
      $.keyword_reset,
      choice(
        $.object_reference,
        $.keyword_all,
        seq($.keyword_session, $.keyword_authorization),
        $.keyword_role,
      ),
    ),

    _transaction_mode: $ => seq(
      $.keyword_isolation,
      $.keyword_level,
      choice(
        $.keyword_serializable,
        seq($.keyword_repeatable, $.keyword_read),
        seq($.keyword_read, $.keyword_committed),
        seq($.keyword_read, $.keyword_uncommitted),
        $.keyword_snapshot,
      ),
      optional(choice(
        seq($.keyword_read, $.keyword_write),
        seq($.keyword_read, $.keyword_only),
      )),
      optional(seq(optional($.keyword_not), $.keyword_deferrable)),
    ),

    set_statement: $ => seq(
      $.keyword_set,
      choice(
        seq(
          comma_list(
            choice($.keyword_nocount, $.keyword_xact_abort, $.tsql_option_name),
            true,
          ),
          choice($.keyword_on, $.keyword_off),
        ),
        // T-SQL: SET ROWCOUNT 5
        seq($.tsql_option_name, choice($.literal, $.identifier)),
        seq(
          $.keyword_statistics,
          comma_list($.tsql_option_name, true),
          choice($.keyword_on, $.keyword_off),
        ),
        seq(
          $.keyword_identity_insert,
          $.object_reference,
          choice($.keyword_on, $.keyword_off),
        ),
        seq(
          optional(choice($.keyword_session, $.keyword_local, $.keyword_global)),
          choice(
            seq(
              $.object_reference,
              choice($.keyword_to, '=', $.tsql_compound_assignment_operator),
              comma_list(
                choice($._expression, $.keyword_default, $.keyword_on, $.keyword_off),
                true,
              ),
            ),
            // T-SQL: SET @c = CURSOR FOR SELECT ...
            seq(
              $.object_reference,
              '=',
              $.keyword_cursor,
              repeat($._cursor_option),
              $.keyword_for,
              field('query', alias($.create_query, $.cursor_query)),
            ),
            // T-SQL: SET @x.modify('...')
            $.invocation,
            // MySQL
            seq(
              $.keyword_password,
              optional(seq($.keyword_for, $._account)),
              '=',
              $._expression,
            ),
            seq($.keyword_schema, $.literal),
            seq(
              $.keyword_names,
              choice($.literal, $.identifier),
              optional(seq($.keyword_collate, choice($.literal, $.identifier))),
            ),
            seq($.keyword_time, $.keyword_zone, choice($.literal, $.keyword_local, $.keyword_default)),
            seq($.keyword_session, $.keyword_authorization, choice($.identifier, $.keyword_default)),
            seq($.keyword_role, choice($.identifier, $.keyword_none)),
          ),
        ),
        seq($.keyword_constraints, choice($.keyword_all, comma_list($.identifier, true)), choice($.keyword_deferred, $.keyword_immediate)),
        seq($.keyword_transaction, $._transaction_mode),
        seq($.keyword_transaction, $.keyword_snapshot, $._transaction_mode),
        seq($.keyword_session, $.keyword_characteristics, $.keyword_as, $.keyword_transaction, $._transaction_mode),
      ),
    ),

    tsql_option_name: $ => $._identifier,

    permission_statement: $ => prec.right(choice(
      seq(
        $.keyword_grant,
        $._permission_scope,
        $.keyword_to,
        comma_list($._principal, true),
        optional(seq($.keyword_with, choice($.keyword_grant, $.keyword_admin), $.keyword_option)),
        optional(seq($.keyword_as, field('grantor', $.identifier))),
      ),
      seq(
        $.keyword_deny,
        $._permission_scope,
        $.keyword_to,
        comma_list($._principal, true),
        optional($.keyword_cascade),
        optional(seq($.keyword_as, field('grantor', $.identifier))),
      ),
      seq(
        $.keyword_revoke,
        optional(seq(choice($.keyword_grant, $.keyword_admin), $.keyword_option, $.keyword_for)),
        $._permission_scope,
        choice($.keyword_from, $.keyword_to),
        comma_list($._principal, true),
        optional($.keyword_cascade),
        optional(seq($.keyword_as, field('grantor', $.identifier))),
      ),
    )),

    _permission_scope: $ => seq(
      comma_list($.permission, true),
      optional(seq(
        $.keyword_on,
        choice(
          $.keyword_tables,
          seq(
            optional(choice(
              seq(
                choice(
                  $.keyword_table,
                  $.keyword_schema,
                  $.keyword_database,
                  $.keyword_sequence,
                  $.keyword_type,
                ),
                optional('::'),
              ),
              seq(field('class', $.identifier), '::'),
            )),
            $.object_reference,
            optional(alias($._column_list, $.list)),
          ),
          // MySQL
          seq(field('database', $.identifier), $._dot, '*'),
          seq('*', optional(seq($._dot, '*'))),
          seq(
            choice($.keyword_function, $.keyword_procedure),
            $.object_reference,
            optional($.function_arguments),
          ),
          seq(
            $.keyword_all,
            field('class', $.identifier),
            $.keyword_in,
            $.keyword_schema,
            comma_list($.identifier, true),
          ),
        ),
      )),
    ),

    permission: $ => seq(
      repeat1($._identifier),
      optional(paren_list(field('column', $.identifier), true)),
    ),

    _with_data: $ => seq($.keyword_with, optional($.keyword_no), $.keyword_data),

    create_query: $ => choice($._dml_read, $._values_query, $._values_subquery),

    create_view: $ => prec.right(
      seq(
        $.keyword_create,
        optional($._or_replace),
        // MySQL
        optional(seq($.keyword_algorithm, '=', $.identifier)),
        optional($._definer),
        optional(seq($.keyword_sql, $.function_security)),
        optional($._temporary),
        optional($.keyword_recursive),
        $.keyword_view,
        optional($._if_not_exists),
        $.object_reference,
        optional(paren_list($.identifier)),
        optional(choice($.function_schema_binding, $.storage_parameters)),
        $.keyword_as,
        $.create_query,
        optional($._view_check),
      ),
    ),

    _view_check: $ => seq(
      $.keyword_with,
      optional(
        choice(
          $.keyword_local,
          $.keyword_cascaded,
        )
      ),
      $._check_option,
    ),

    create_materialized_view: $ => prec.right(
      seq(
        $.keyword_create,
        optional($._or_replace),
        $.keyword_materialized,
        $.keyword_view,
        optional($._if_not_exists),
        $.object_reference,
        repeat(choice(
          paren_list($.identifier, true),
          seq($.keyword_using, field('method', $.identifier)),
          $.storage_parameters,
          $.tablespace,
        )),
        $.keyword_as,
        $.create_query,
        optional($._with_data),
      ),
    ),

    // Postgres row level security
    create_policy: $ => prec.right(
      seq(
        $.keyword_create,
        $.keyword_policy,
        $.object_reference,
        $.keyword_on,
        $.object_reference,
        optional(
          seq(
            $.keyword_as,
            choice(
              $.keyword_permissive,
              $.keyword_restrictive,
            ),
          ),
        ),
        optional(
          seq(
            $.keyword_for,
            choice(
              $.keyword_all,
              $.keyword_select,
              $.keyword_insert,
              $.keyword_update,
              $.keyword_delete,
            ),
          ),
        ),
        optional(
          seq(
            $.keyword_to,
            choice(
              $.object_reference,
              $.keyword_public,
              $.keyword_current_role,
              $.keyword_current_user,
              $.keyword_session_user,
            ),
            repeat(
              seq(
                ',',
                choice(
                  $.object_reference,
                  $.keyword_public,
                  $.keyword_current_role,
                  $.keyword_current_user,
                  $.keyword_session_user,
                ),
              ),
            ),
          ),
        ),
        optional(
          seq(
            $.keyword_using,
            $.parenthesized_expression,
          ),
        ),
        optional(
          seq(
            $.keyword_with,
            $.keyword_check,
            $.parenthesized_expression,
          ),
        ),
      ),
    ),

    // This is only used in create function statement, it is not needed to check
    // the start tag match the end one. The usage of this syntax in other
    // context is done by _dollar_string.
    dollar_quote: () => /\$[^\$]*\$/,

    create_function: $ => prec.right(seq(
      $.keyword_create,
      optional($._or_replace),
      optional($._definer),
      $.keyword_function,
      $.object_reference,
      $.function_arguments,
      // PostgreSQL functions with OUT arguments have no RETURNS clause.
      optional(seq(
        $.keyword_returns,
        choice(
          seq($._type, optional($._character_set)),
          seq($.keyword_setof, $._type),
          seq($.keyword_table, optional($.column_definitions)),
          seq(field('return_variable', $.identifier), $.keyword_table, $.column_definitions),
          $.keyword_trigger,
        ),
      )),
      repeat(
        choice(
          $.function_language,
          $.function_set_option,
          $.function_volatility,
          $.function_leakproof,
          $.function_security,
          $.function_safety,
          $.function_execute_as,
          $.function_schema_binding,
          $.function_option,
          $.function_strictness,
          $.function_cost,
          $.function_rows,
          $.function_support,
          alias($._mysql_characteristic, $.function_option),
          alias($._not_deterministic, $.function_option),
        ),
      ),
      // ensure that there's only one function body -- other specifiers are less
      // variable but the body can have all manner of conflicting stuff
      $.function_body,
      repeat(
        choice(
          $.function_language,
          seq($._set_option_start, $.function_set_option),
          $.function_volatility,
          $.function_leakproof,
          $.function_security,
          $.function_safety,
          $.function_strictness,
          $.function_cost,
          $.function_rows,
          $.function_support,
        ),
      ),
    )),

    create_procedure: $ => prec.right(seq(
      $.keyword_create,
      optional($._or_replace),
      optional($._definer),
      $.keyword_procedure,
      $.object_reference,
      optional(choice($.function_arguments, $.tsql_parameter_declarations)),
      repeat(
        choice(
          $.function_language,
          $.function_set_option,
          $.function_security,
          $.function_safety,
          $.function_execute_as,
          $.function_schema_binding,
          $.function_native_compilation,
          $.function_option,
          alias($._mysql_characteristic, $.function_option),
        ),
      ),
      choice(
        $.function_body,
        alias($._statement_list_body, $.function_body),
        alias($._continued_body, $.function_body),
        // MySQL: a body without BEGIN
        alias($._single_procedure_statement, $.function_body),
      ),
      repeat(
        choice(
          $.function_language,
          seq($._set_option_start, $.function_set_option),
          $.function_security,
          $.function_safety,
        ),
      ),
    )),

    alter_procedure: $ => prec.right(seq(
      $.keyword_alter,
      $.keyword_procedure,
      $.object_reference,
      optional(choice($.function_arguments, $.tsql_parameter_declarations)),
      repeat(
        choice(
          $.function_language,
          $.function_set_option,
          $.function_security,
          $.function_safety,
          $.function_execute_as,
          $.function_schema_binding,
          $.function_native_compilation,
          $.function_option,
        ),
      ),
      choice(
        $.function_body,
        alias($._statement_list_body, $.function_body),
        alias($._continued_body, $.function_body),
      ),
      repeat(
        choice(
          $.function_language,
          seq($._set_option_start, $.function_set_option),
          $.function_security,
          $.function_safety,
        ),
      ),
    )),

    alter_function: $ => prec.right(seq(
      $.keyword_alter,
      $.keyword_function,
      $.object_reference,
      $.function_arguments,
      $.keyword_returns,
      choice(
        $._type,
        seq($.keyword_setof, $._type),
        seq($.keyword_table, optional($.column_definitions)),
        seq(field('return_variable', $.identifier), $.keyword_table, $.column_definitions),
        $.keyword_trigger,
      ),
      repeat(
        choice(
          $.function_language,
          $.function_set_option,
          $.function_volatility,
          $.function_leakproof,
          $.function_security,
          $.function_safety,
          $.function_execute_as,
          $.function_schema_binding,
          $.function_option,
          $.function_strictness,
          $.function_cost,
          $.function_rows,
          $.function_support,
        ),
      ),
      $.function_body,
      repeat(
        choice(
          $.function_language,
          seq($._set_option_start, $.function_set_option),
          $.function_volatility,
          $.function_leakproof,
          $.function_security,
          $.function_safety,
          $.function_strictness,
          $.function_cost,
          $.function_rows,
          $.function_support,
        ),
      ),
    )),

    _function_return: $ => seq(
      $.keyword_return,
      choice(
        $._expression,
        seq($.keyword_query, $._dml_read),
      ),
    ),

    tsql_parameter_declarations: $ => seq(
      $.tsql_parameter,
      repeat(seq(',', $.tsql_parameter)),
    ),

    tsql_parameter: $ => seq(
      field('name', $.identifier),
      optional($.keyword_as),
      choice(field('type', $._type), seq(field('type', $.keyword_cursor), optional($.keyword_varying))),
      optional($.keyword_readonly),
      optional(seq(choice($.keyword_default, '='), $._expression)),
      optional(choice($.keyword_output, $.keyword_out)),
    ),

    function_declaration: $ => choice(
      seq(
        $.identifier,
        optional($.keyword_constant),
        $._plpgsql_type,
        optional($._not_null),
        optional(seq(
          choice(':=', '=', $.keyword_default),
          $._expression,
        )),
        ';',
      ),
      seq(
        $.identifier,
        $.keyword_cursor,
        optional($.function_arguments),
        choice($.keyword_for, $.keyword_is),
        // The scanner ends the query before the `;`. The precedence keeps the
        // declaration, because a quoted body can also start with a statement.
        $._cursor_declaration_query,
        ';',
      ),
      seq(
        $.identifier,
        $.keyword_alias,
        $.keyword_for,
        choice($.parameter, $.identifier),
        ';',
      ),
    ),

    _cursor_declaration_query: $ => prec(2, seq($._dml_read, optional($._statement_end))),

    _plpgsql_type: $ => choice(
      $._type,
      seq($.object_reference, '%', choice($.keyword_type, $.keyword_rowtype)),
    ),

    do_statement: $ => prec.right(seq(
      $.keyword_do,
      optional($.function_language),
      alias($._do_body, $.function_body),
      optional($.function_language),
    )),

    _do_body: $ => choice(
      seq(optional($._body_language), $._plpgsql_quoted_body),
      seq(optional($._body_language), alias($._literal_string, $.literal)),
    ),

    _plpgsql_quoted_body: $ => seq(
      alias($._dollar_quoted_string_start_tag, $.dollar_quote),
      repeat($.plpgsql_directive),
      $._labeled_plpgsql_block,
      optional(';'),
      alias($._dollar_quoted_string_end_tag, $.dollar_quote),
    ),

    plpgsql_directive: _ => token(/#(option|variable_conflict|print_strict_params)[ \t]+[A-Za-z_]+/),

    call_statement: $ => seq($.keyword_call, $.invocation),

    lock_statement: $ => seq(
      $.keyword_lock,
      choice(
        seq(
          optional($.keyword_table),
          comma_list($.object_reference, true),
          optional(seq($.keyword_in, repeat1($.lock_mode), $.keyword_mode)),
          optional($.keyword_nowait),
        ),
        // MySQL
        seq(
          $.keyword_tables,
          comma_list(
            seq(
              $.object_reference,
              optional(seq($.keyword_as, field('alias', $.identifier))),
              choice(
                seq($.keyword_read, optional($.keyword_local)),
                $.keyword_write,
              ),
            ),
            true,
          ),
        ),
      ),
    ),

    unlock_statement: $ => seq(
      $.keyword_unlock,
      choice($.keyword_table, $.keyword_tables),
    ),

    analyze_statement: $ => prec.right(seq(
      $.keyword_analyze,
      optional($.keyword_verbose),
      optional($.keyword_table),
      comma_list(
        seq($.object_reference, optional(paren_list($.field, true))),
      ),
    )),

    cluster_statement: $ => prec.right(seq(
      $.keyword_cluster,
      optional($.keyword_verbose),
      optional(seq(
        $.object_reference,
        optional(seq($.keyword_using, field('index_name', $.identifier))),
      )),
    )),

    reindex_statement: $ => prec.right(seq(
      $.keyword_reindex,
      optional(choice(
        $.keyword_index,
        $.keyword_table,
        $.keyword_schema,
        $.keyword_database,
        $.keyword_system,
      )),
      optional($.keyword_concurrently),
      optional($.object_reference),
    )),

    // T-SQL
    update_statistics_statement: $ => prec.right(seq(
      $.keyword_update,
      $.keyword_statistics,
      $.object_reference,
      optional(choice(
        field('statistics_name', $.identifier),
        paren_list(field('statistics_name', $.identifier), true),
      )),
      optional($._statistics_options),
    )),

    _statistics_options: $ => seq(
      $.keyword_with,
      comma_list($._statistics_option, true),
    ),

    _statistics_option: $ => prec.right(seq(
      $.tsql_option_name,
      optional(choice(
        seq('=', choice($.keyword_on, $.keyword_off, $.literal)),
        seq($.literal, choice($.tsql_option_name, $.keyword_rows)),
      )),
    )),

    dbcc_statement: $ => prec.right(seq(
      $.keyword_dbcc,
      field('command', $.identifier),
      optional(paren_list($._expression)),
      optional($._statistics_options),
    )),

    kill_statement: $ => seq($.keyword_kill, $._expression),

    // MySQL
    load_data_statement: $ => prec.right(seq(
      $.keyword_load,
      choice($.keyword_data, $.keyword_xml),
      optional(choice($._load_priority, $.keyword_local)),
      optional($.keyword_local),
      $.keyword_infile,
      alias($._literal_string, $.literal),
      optional(choice($.keyword_replace, $.keyword_ignore)),
      $.keyword_into,
      $.keyword_table,
      $.object_reference,
      optional($._statement_text),
    )),

    _load_priority: _ => make_keyword_choice('low_priority', 'concurrent'),

    bulk_insert_statement: $ => prec.right(seq(
      $.keyword_bulk,
      $.keyword_insert,
      $.object_reference,
      $.keyword_from,
      field('path', alias($._literal_string, $.literal)),
      optional($.storage_parameters),
    )),

    lock_mode: $ => $._identifier,

    _plpgsql_block: $ => seq(
      optional(seq($.keyword_declare, repeat1($.function_declaration))),
      $.keyword_begin,
      repeat($._plpgsql_item),
      optional($.exception_clause),
      $.keyword_end,
      optional(field('end_label', $.identifier)),
    ),

    _plpgsql_item: $ => seq($._plpgsql_statement, ';'),

    _plpgsql_statement: $ => choice(
      seq(
        alias($._plpgsql_sql, $.statement),
        $._statement_end,
        optional(seq(alias($._trailing_into, $.statement), $._statement_end)),
      ),
      $._plpgsql_return,
      alias($._plpgsql_assignment, $.assignment),
      alias($._plpgsql_if, $.if_statement),
      alias($._plpgsql_while, $.while_statement),
      alias($._plpgsql_execute, $.execute_statement),
      alias($._labeled_plpgsql_block, $.begin_end_block),
      $.for_statement,
      $.loop_statement,
      $.case_statement,
      $.exit_statement,
      $.raise_statement,
      $.perform_statement,
      $.get_diagnostics_statement,
      $.assert_statement,
      $.keyword_null,
    ),

    _plpgsql_sql: $ => choice(
      $._ddl_statement,
      $._dml_write,
      optional_parenthesis($._dml_read),
      $.open_cursor_statement,
      $.fetch_cursor_statement,
      $.close_cursor_statement,
      $.call_statement,
      $.lock_statement,
      $.tsql_transaction_action,
    ),

    _labeled_plpgsql_block: $ => seq(optional($._block_label), $._plpgsql_block),

    _block_label: $ => seq('<<', field('label', $.identifier), '>>'),

    _plpgsql_return: $ => seq(
      $.keyword_return,
      optional(choice(
        seq($._expression, optional($.from)),
        seq($.keyword_next, optional($._expression)),
        seq($.keyword_query, choice(
          $._dml_read,
          $._values_query,
          alias($._dml_write, $.statement),
          alias($._plpgsql_execute, $.execute_statement),
        )),
      )),
    ),

    _plpgsql_assignment: $ => seq(
      field('left', alias($._qualified_field, $.field)),
      repeat($._target_subscript),
      choice(':=', '='),
      field('right', $._expression),
      optional($.from),
    ),

    _plpgsql_execute: $ => seq(
      $.keyword_execute,
      field('command', $._expression),
      repeat(choice(
        seq($.keyword_into, optional($.keyword_strict), comma_list(field('target', $.identifier), true)),
        seq($.keyword_using, comma_list(field('parameter', $._expression), true)),
      )),
    ),

    _plpgsql_if: $ => seq(
      $.keyword_if,
      field('condition', $._expression),
      optional($.from),
      $.keyword_then,
      repeat($._plpgsql_item),
      repeat($.elsif_clause),
      optional($.else_clause),
      $.keyword_end,
      $.keyword_if,
    ),

    elsif_clause: $ => seq(
      choice($.keyword_elsif, $.keyword_elseif),
      field('condition', $._expression),
      $.keyword_then,
      repeat($._plpgsql_item),
    ),

    else_clause: $ => seq($.keyword_else, repeat($._plpgsql_item)),

    case_statement: $ => seq(
      $.keyword_case,
      optional(field('value', $._expression)),
      repeat1(alias($._plpgsql_when, $.when_clause)),
      optional($.else_clause),
      $.keyword_end,
      $.keyword_case,
    ),

    _plpgsql_when: $ => seq(
      $.keyword_when,
      comma_list(field('condition', $._expression), true),
      $.keyword_then,
      repeat($._plpgsql_item),
    ),

    _plpgsql_loop_body: $ => seq(
      $.keyword_loop,
      repeat($._plpgsql_item),
      $.keyword_end,
      $.keyword_loop,
      optional(field('end_label', $.identifier)),
    ),

    loop_statement: $ => seq(optional($._block_label), $._plpgsql_loop_body),

    _plpgsql_while: $ => seq(
      optional($._block_label),
      $.keyword_while,
      field('condition', $._expression),
      $._plpgsql_loop_body,
    ),

    for_statement: $ => seq(
      optional($._block_label),
      choice(
        seq(
          $.keyword_for,
          comma_list(field('variable', $.identifier), true),
          $.keyword_in,
          choice(
            $._plpgsql_range,
            field('source', alias(choice($._dml_read, $._values_query, $._dml_write), $.subquery)),
            field('source', alias($._plpgsql_execute, $.execute_statement)),
            field('source', choice($.invocation, alias($._qualified_field, $.field))),
          ),
        ),
        seq(
          $.keyword_foreach,
          comma_list(field('variable', $.identifier), true),
          optional(seq($.keyword_slice, alias($._natural_number, $.literal))),
          $.keyword_in,
          $.keyword_array,
          field('source', $._expression),
        ),
      ),
      $._plpgsql_loop_body,
    ),

    _plpgsql_range: $ => seq(
      optional($.keyword_reverse),
      field('low', choice(
        alias($._range_start, $.literal),
        $.literal,
        $.invocation,
        alias($._qualified_field, $.field),
      )),
      '..',
      field('high', $._expression),
      optional(seq($.keyword_by, field('step', $._expression))),
    ),

    exit_statement: $ => seq(
      choice($.keyword_exit, $.keyword_continue),
      optional(field('label', $.identifier)),
      optional(seq($.keyword_when, field('condition', $._expression))),
    ),

    raise_statement: $ => seq(
      $.keyword_raise,
      optional(field('level', $.identifier)),
      optional(seq(
        field('message', alias($._literal_string, $.literal)),
        repeat(seq(',', field('argument', $._expression))),
      )),
      optional(seq($.keyword_using, comma_list($.raise_option, true))),
    ),

    raise_option: $ => seq(
      field('name', $.identifier),
      choice('=', ':='),
      field('value', $._expression),
    ),

    perform_statement: $ => seq(
      $.keyword_perform,
      $.select_expression,
      optional(choice($.from, $.where)),
    ),

    get_diagnostics_statement: $ => seq(
      $.keyword_get,
      optional(choice($.keyword_current, $.keyword_stacked)),
      $.keyword_diagnostics,
      comma_list(seq(
        field('target', $.identifier),
        choice('=', ':='),
        field('item', $.identifier),
      ), true),
    ),

    assert_statement: $ => seq(
      $.keyword_assert,
      field('condition', $._expression),
      optional(seq(',', field('message', $._expression))),
    ),

    exception_clause: $ => seq(
      $.keyword_exception,
      repeat1($.exception_handler),
    ),

    exception_handler: $ => seq(
      $.keyword_when,
      $.exception_condition,
      repeat(seq($.keyword_or, $.exception_condition)),
      $.keyword_then,
      repeat($._plpgsql_item),
    ),

    exception_condition: $ => seq(
      $.identifier,
      optional(alias($._single_quote_string, $.literal)),
    ),

    _function_body_statement: $ => choice(
      $.statement,
      $._function_return,
    ),

    _tsql_function_body_statement: $ => seq(
      optional($.keyword_as),
      $._begin_end,
    ),

    _statement_list_body: $ => prec.right(seq(
      $.keyword_as,
      $._simple_block_item,
      $._statement_end,
      repeat(choice($._block_item, ';')),
      $._batch_end,
    )),

    // T-SQL: a procedure ends at the end of its batch, not at the first `END`.
    _continued_body: $ => seq(
      $.keyword_as,
      $._begin_end,
      $._body_continues,
      repeat(choice($._block_item, ';')),
      $._batch_end,
    ),

    function_body: $ => choice(
      seq(
        $.keyword_as,
        $.keyword_return,
        $._select_statement,
      ),
      seq($._function_return, $._statement_end),
      seq(
        optional($.keyword_as),
        $.keyword_begin,
        $.keyword_atomic,
        optional($.tsql_atomic_block_options),
        repeat1(
          seq(
            $._function_body_statement,
            $._statement_end,
            optional(';'),
          ),
        ),
        $.keyword_end,
      ),
      seq(
        $.keyword_as,
        optional($._body_language),
        choice(
          $._plpgsql_quoted_body,
          // A body in another language, or a body nested in a quoted body.
          alias($._dollar_quoted_string, $.literal),
          seq(
            alias($._dollar_quoted_string_start_tag, $.dollar_quote),
            repeat1(seq(
              $._function_body_statement,
              $._statement_end,
              optional(';'),
            )),
            alias($._dollar_quoted_string_end_tag, $.dollar_quote),
          ),
        ),
      ),
      seq(
        $.keyword_as,
        alias(
          choice(
            $._single_quote_string,
            $._double_quote_string,
          ),
          $.literal
        ),
        // PostgreSQL: the object file and the C symbol
        optional(seq(',', field('link_symbol', alias($._single_quote_string, $.literal)))),
      ),
      // T-SQL: a CLR method
      seq($.keyword_as, $.keyword_external, $.keyword_name, field('method', $.object_reference)),
      $._tsql_function_body_statement,
    ),

    function_set_option: $ => seq(
      $.keyword_set,
      $.set_configuration,
    ),

    function_language: $ => seq(
      $.keyword_language,
      alias($._routine_language, $.identifier),
    ),

    function_volatility: $ => choice(
      $.keyword_immutable,
      $.keyword_stable,
      $.keyword_volatile,
    ),

    function_leakproof: $ => seq(
      optional($.keyword_not),
      $.keyword_leakproof,
    ),

    function_security: $ => seq(
      optional($.keyword_external),
      $.keyword_security,
      choice($.keyword_invoker, $.keyword_definer),
    ),

    function_execute_as: $ => seq(
      $.keyword_with,
      $._execute_as,
      repeat(seq(',', $._module_option)),
    ),

    _execute_as: $ => seq(
      choice($.keyword_execute, $.keyword_exec),
      $.keyword_as,
      choice($.keyword_owner, $.keyword_self, $.keyword_caller, $.literal),
    ),

    _module_option: $ => choice(
      $._execute_as,
      $.keyword_schemabinding,
      $._named_module_option,
    ),

    _named_module_option: $ => choice(
      $.function_strictness,
      seq($.tsql_option_name, optional(seq('=', choice($.keyword_on, $.keyword_off)))),
    ),

    _mysql_characteristic: $ => choice(
      $.keyword_deterministic,
      seq(choice($.keyword_reads, $.keyword_modifies), $.keyword_sql, $.keyword_data),
      seq(choice($.keyword_contains, $.keyword_no), $.keyword_sql),
      seq($.keyword_sql, $.function_security),
      seq($.keyword_comment, alias($._literal_string, $.literal)),
    ),

    _not_deterministic: $ => seq($.keyword_not, $.keyword_deterministic),

    _quoted_host: _ => token(/`[^`]*`/),

    // MySQL: DEFINER = user@host
    // MySQL: user@host
    _account: $ => prec.right(seq(
      choice($.identifier, alias($._single_quote_string, $.literal), alias($.parameter, $.identifier)),
      optional($._account_host),
    )),

    _account_host: $ => choice(
      alias($._tsql_parameter, $.identifier),
      seq('@', choice(alias($._literal_string, $.literal), alias($._quoted_host, $.identifier))),
    ),

    _principal: $ => prec.right(seq(
      field('principal', choice($.identifier, alias($._single_quote_string, $.literal), alias($.parameter, $.identifier))),
      optional($._account_host),
    )),

    _account_authentication: $ => prec.right(seq(
      $.keyword_identified,
      optional(seq($.keyword_with, choice($.identifier, alias($._single_quote_string, $.literal)))),
      optional(seq(choice($.keyword_by, $.keyword_as), alias($._single_quote_string, $.literal))),
    )),

    _definer: $ => seq(
      $.keyword_definer,
      '=',
      $._account,
    ),

    function_option: $ => seq(
      $.keyword_with,
      $._named_module_option,
      repeat(seq(',', $._module_option)),
    ),

    function_schema_binding: $ => seq(
      $.keyword_with,
      $.keyword_schemabinding,
      repeat(seq(',', $._module_option)),
    ),

    function_native_compilation: $ => seq(
      $.keyword_with,
      $.keyword_native_compilation,
      ',',
      $.keyword_schemabinding,
    ),

    tsql_atomic_block_options: $ => seq(
      $.keyword_with,
      $._open_paren,
      comma_list($.tsql_atomic_block_option, true),
      $._close_paren,
    ),

    tsql_atomic_block_option: $ => choice(
      seq(
        $.keyword_transaction,
        $.keyword_isolation,
        $.keyword_level,
        '=',
        $.keyword_snapshot,
      ),
      seq(
        $.keyword_language,
        '=',
        $.literal,
      ),
    ),

    function_safety: $ => seq(
      $.keyword_parallel,
      choice(
        $.keyword_safe,
        $.keyword_unsafe,
        $.keyword_restricted,
      ),
    ),

    function_strictness: $ => choice(
      seq(
        choice(
          $.keyword_called,
          seq(
            $.keyword_returns,
            $.keyword_null,
          ),
        ),
        $.keyword_on,
        $.keyword_null,
        $.keyword_input,
      ),
      $.keyword_strict,
    ),

    function_cost: $ => seq(
      $.keyword_cost,
      $._natural_number,
    ),

    function_rows: $ => seq(
      $.keyword_rows,
      $._natural_number,
    ),

    function_support: $ => seq(
      $.keyword_support,
      alias($._literal_string, $.literal),
    ),

    _operator_class: $ => seq(
      field("opclass", $.identifier),
      optional(
        field("opclass_parameters", wrapped_in_parenthesis(comma_list($.term)))
      )
    ),

    composite_field: $ => seq(
      wrapped_in_parenthesis(
        comma_list(
          alias($._index_field, $.field),
          true,
        ),
      ),
      optional($.keyword_hash),
    ),

    _index_field: $ => seq(
      choice(
        field("expression", wrapped_in_parenthesis($._expression)),
        field("function", $.invocation),
        field("column", $._column),
      ),
      optional(seq($.keyword_collate, $._collation)),
      optional($._operator_class),
      optional(choice($.keyword_hash, $.direction)),
      optional(
        seq(
          $.keyword_nulls,
          choice(
            $.keyword_first,
            $.keyword_last
          )
        )
      ),
    ),

    index_fields: $ => wrapped_in_parenthesis(
      comma_list(
        choice(
          $.composite_field,
          alias($._index_field, $.field),
        ),
        true,
      ),
    ),
    tablespace: $ => seq($.keyword_tablespace, $.identifier),
    tablet_split: $ => seq($.keyword_split, $.keyword_into, $._natural_number, $.keyword_tablets),

    covering_columns: $ => seq(
      $.keyword_include,
      $.index_fields,
    ),

    _selective: _ => make_keyword_choice('selective'),

    _document_index_fields: $ => paren_list(alias($._document_index_field, $.field), true),

    _document_index_field: $ => seq(
      field('column', $._column),
      optional(seq($.keyword_type, $.keyword_column, field('type_column', $.identifier))),
      optional(seq($.keyword_language, choice($.literal, $.identifier))),
    ),

    create_index: $ => prec.right(seq(
      $.keyword_create,
      choice(
        seq(
          optional($.keyword_unique),
          optional(choice($.keyword_clustered, $.keyword_nonclustered)),
          $.keyword_index,
          optional($.keyword_concurrently),
          optional($._index_name),
          $._index_target,
        ),
        // T-SQL
        seq(
          choice(
            seq(optional(choice($.keyword_primary, $._selective)), $.keyword_xml),
            $.keyword_fulltext,
            $.keyword_spatial,
          ),
          $.keyword_index,
          optional($._index_name),
          $.keyword_on,
          $.object_reference,
          alias($._document_index_fields, $.index_fields),
          optional($._statement_text),
        ),
        seq(
          optional(choice($.keyword_clustered, $.keyword_nonclustered)),
          $.keyword_columnstore,
          $.keyword_index,
          $._index_name,
          $.keyword_on,
          $.object_reference,
          optional($.index_fields),
        ),
      ),
      repeat(choice(
        $.covering_columns,
        $.tablespace,
        $.tablet_split,
        $.where,
        $.storage_parameters,
        $.filegroup_clause,
      )),
    )),

    _index_name: $ => seq(
      optional($._if_not_exists),
      optional(seq(field('schema', $.identifier), $._dot)),
      field("column", $._column),
    ),

    _index_target: $ => seq(
      $.keyword_on,
      optional($.keyword_only),
      $.object_reference,
      optional(seq($.keyword_using, $._index_method)),
      $.index_fields,
    ),

    _index_method: $ => choice(
      $.keyword_btree,
      $.keyword_hash,
      $.keyword_gist,
      $.keyword_spgist,
      $.keyword_gin,
      $.keyword_brin,
    ),

    create_schema: $ => prec.right(seq(
      $.keyword_create,
      $.keyword_schema,
      choice(
        seq(
          optional($._if_not_exists),
          $.identifier,
          optional(seq($.keyword_authorization, $.identifier)),
        ),
        seq(
          $.keyword_authorization,
          $.identifier,
        ),
      ),
    )),

    _with_settings: $ => seq(
      choice(
        field('name', $.identifier),
        seq(
          optional($.keyword_default),
          choice(seq($.keyword_character, $.keyword_set), $.keyword_collate),
        ),
      ),
      optional('='),
      field('value', choice($.identifier, alias($._single_quote_string, $.literal))),
    ),

    create_domain: $ => prec.right(seq(
      $.keyword_create,
      $.keyword_domain,
      $.object_reference,
      optional($.keyword_as),
      field('type', $._type),
      repeat($._column_constraint),
    )),

    // T-SQL
    create_synonym: $ => seq(
      $.keyword_create,
      $.keyword_synonym,
      $.object_reference,
      $.keyword_for,
      field('target', $.object_reference),
    ),

    create_login: $ => prec.right(seq(
      $.keyword_create,
      $.keyword_login,
      $.identifier,
      optional(seq($.keyword_from, field('source', $.identifier))),
      optional(seq($.keyword_with, comma_list($._principal_option, true))),
    )),

    _principal_option: $ => seq(
      choice($.keyword_password, field('option', $.identifier)),
      '=',
      field('value', choice($.literal, $.identifier, $.keyword_on, $.keyword_off)),
      optional(alias('MUST_CHANGE', $.identifier)),
    ),

    create_statistics: $ => prec.right(seq(
      $.keyword_create,
      $.keyword_statistics,
      optional($._if_not_exists),
      field('name', $.object_reference),
      choice(
        // T-SQL
        seq(
          $.keyword_on,
          $.object_reference,
          paren_list($.field, true),
          optional($.where),
          optional($._statistics_options),
        ),
        // PostgreSQL
        seq(
          optional(paren_list(field('kind', $.identifier), true)),
          $.keyword_on,
          comma_list(choice($.field, $.parenthesized_expression), true),
          $.keyword_from,
          $.object_reference,
        ),
      ),
    )),

    create_database: $ => prec.right(seq(
      $.keyword_create,
      $.keyword_database,
      optional($._if_not_exists),
      $.identifier,
      // T-SQL: ON PRIMARY (NAME = x, ...) LOG ON (...)
      optional(seq($.keyword_on, $._statement_text)),
      optional($.keyword_with),
      repeat(
        $._with_settings
      ),
    )),

    create_role: $ => prec.right(seq(
      $.keyword_create,
      choice(
        $.keyword_user,
        $.keyword_role,
        $.keyword_group,
      ),
      optional($._if_not_exists),
      $._account,
      optional($._account_authentication),
      // T-SQL
      optional(choice(
        seq(
          choice($.keyword_for, $.keyword_from),
          $.keyword_login,
          field('login', $.identifier),
        ),
        seq($.keyword_without, $.keyword_login),
      )),
      optional($.keyword_with),
      repeat(
        choice(
          $._user_access_role_config,
          $._role_options,
          $._principal_option,
        ),
      ),
    )),

    _role_options: $ => choice(
      field("option", $.identifier),
      seq(
        $.keyword_valid,
        $.keyword_until,
        field("valid_until", alias($._literal_string, $.literal))
      ),
      seq(
        $.keyword_connection,
        $.keyword_limit,
        field("connection_limit", alias($._integer, $.literal))
      ),
      seq(
        optional($.keyword_encrypted),
        $.keyword_password,
        choice(
          field("password", alias($._literal_string, $.literal)),
          $.keyword_null,
        ),
      ),
    ),

    _user_access_role_config: $ => seq(
      choice(
        seq(optional($.keyword_in), $.keyword_role),
        seq($.keyword_in, $.keyword_group),
        $.keyword_admin,
        $.keyword_user,
      ),
      comma_list($.identifier, true),
    ),

    create_sequence: $ => seq(
      $.keyword_create,
      optional(
        choice(
          choice($.keyword_temporary, $.keyword_temp),
          $.keyword_unlogged,
        )
      ),
      $.keyword_sequence,
      optional($._if_not_exists),
      $.object_reference,
      repeat($._sequence_option),
    ),

    _sequence_option: $ => choice(
      seq($.keyword_as, $._type),
      seq($.keyword_increment, optional($.keyword_by), field("increment", alias($._integer, $.literal))),
      seq($.keyword_minvalue, choice($.literal, seq($.keyword_no, $.keyword_minvalue))),
      seq($.keyword_no, $.keyword_minvalue),
      seq($.keyword_maxvalue, choice($.literal, seq($.keyword_no, $.keyword_maxvalue))),
      seq($.keyword_no, $.keyword_maxvalue),
      seq($.keyword_start, optional($.keyword_with), field("start", alias($._integer, $.literal))),
      seq($.keyword_cache, field("cache", alias($._integer, $.literal))),
      seq($.keyword_no, $.keyword_cache),
      seq(optional($.keyword_no), $.keyword_cycle),
      seq($.keyword_sequence, $.keyword_name, $.object_reference),
      seq($.keyword_owned, $.keyword_by, choice($.keyword_none, $.object_reference)),
    ),

    create_extension: $ => prec.right(seq(
      $.keyword_create,
      $.keyword_extension,
      optional($._if_not_exists),
      $.identifier,
      optional($.keyword_with),
      optional(seq($.keyword_schema, $.identifier)),
      optional(seq($.keyword_version, choice($.identifier, alias($._literal_string, $.literal)))),
      optional($.keyword_cascade),
    )),

    // MySQL
    create_event: $ => seq(
      $.keyword_create,
      optional($._or_replace),
      optional($._definer),
      $.keyword_event,
      optional($._if_not_exists),
      $.object_reference,
      $._event_schedule,
      $.keyword_do,
      choice(
        alias($._begin_end, $.function_body),
        alias($._single_statement_body, $.function_body),
      ),
    ),

    create_trigger: $ => seq(
      $.keyword_create,
      optional($._or_replace),
      optional($._definer),
      optional($.keyword_constraint),
      // sqlite
      optional($._temporary),
      $.keyword_trigger,
      // sqlite/mariadb
      optional($._if_not_exists),
      $.object_reference,
      $._trigger_timing,
      $._create_trigger_event,
      repeat(seq($.keyword_or, $._create_trigger_event)),
      $.keyword_on,
      $.object_reference,
      repeat(
        choice(
          seq($.keyword_from, $.object_reference),
          choice(
            seq($.keyword_not, $.keyword_deferrable),
            $.keyword_deferrable,
            seq($.keyword_initially, $.keyword_immediate),
            seq($.keyword_initially, $.keyword_deferred),
          ),
          seq(
            $.keyword_referencing,
            repeat1(seq(choice($.keyword_old, $.keyword_new), $.keyword_table, optional($.keyword_as), $.identifier)),
          ),
          seq(
            $.keyword_for,
            optional($.keyword_each),
            choice($.keyword_row, $.keyword_statement),
            // mariadb
            optional(seq(choice($.keyword_follows, $.keyword_precedes), $.identifier)),
          ),
        ),
      ),
      $._trigger_action,
    ),

    _trigger_action: $ => choice(
      seq(
        optional(seq($.keyword_when, wrapped_in_parenthesis($._expression))),
        $._trigger_execution,
      ),
      seq(
        optional(seq($.keyword_when, $._expression)),
        alias($._begin_end, $.function_body),
      ),
      // MySQL
      alias($._single_statement_body, $.function_body),
    ),

    _single_procedure_statement: $ => choice(
      alias($._dml_write, $.statement),
      alias($._single_call_statement, $.statement),
      alias($._dml_read, $.statement),
      $._single_control_statement,
    ),

    _single_control_statement: $ => choice(
      alias($._mysql_if, $.if_statement),
      alias($._mysql_case, $.case_statement),
      alias($._mysql_while, $.while_statement),
    ),

    _single_statement_body: $ => choice(
      alias($._single_set_statement, $.statement),
      alias($._dml_write, $.statement),
      alias($._single_call_statement, $.statement),
      $._single_control_statement,
    ),

    _single_set_statement: $ => $.set_statement,

    _single_call_statement: $ => $.call_statement,

    _trigger_timing: $ => choice(
      $.keyword_before,
      $.keyword_after,
      seq($.keyword_instead, $.keyword_of),
    ),

    _trigger_execution: $ => seq(
      $.keyword_execute,
      choice($.keyword_function, $.keyword_procedure),
      $.object_reference,
      paren_list(field('parameter', $.term)),
    ),

    _create_tsql_trigger: $ => seq(
      $.keyword_create,
      optional($._or_replace),
      $._tsql_trigger_definition,
    ),

    alter_trigger: $ => seq(
      $.keyword_alter,
      $._tsql_trigger_definition,
    ),

    _tsql_trigger_option: $ => choice(
      $.function_execute_as,
      $.function_schema_binding,
      $.function_option,
    ),

    _tsql_trigger_definition: $ => seq(
      $.keyword_trigger,
      $.object_reference,
      $.keyword_on,
      choice(
        seq(
          $.object_reference,
          optional($._tsql_trigger_option),
          choice(
            $.keyword_for,
            $.keyword_after,
            seq($.keyword_instead, $.keyword_of),
          ),
          comma_list(choice($.keyword_insert, $.keyword_update, $.keyword_delete), true),
        ),
        seq(
          choice($.keyword_database, seq($.keyword_all, $.keyword_server)),
          optional($._tsql_trigger_option),
          choice($.keyword_for, $.keyword_after),
          comma_list(field('event', $.identifier), true),
        ),
      ),
      optional(seq($.keyword_not, $.keyword_for, $.keyword_replication)),
      choice(
        alias($._tsql_function_body_statement, $.function_body),
        alias($._statement_list_body, $.function_body),
        alias($._continued_body, $.function_body),
      ),
    ),

    _create_trigger_event: $ => choice(
      $.keyword_insert,
      seq(
        $.keyword_update,
        optional(
          seq(
            $.keyword_of,
            comma_list($.identifier, true),
          ),
        ),
      ),
      $.keyword_delete,
      $.keyword_truncate,
    ),

    create_type: $ => prec.right(seq(
      $.keyword_create,
      $.keyword_type,
      $.object_reference,
      optional(
        seq(
          choice(
            seq(
              $.keyword_as,
              $.column_definitions,
              optional(seq($.keyword_collate, $.identifier))
            ),
            seq(
              $.keyword_as,
              $.keyword_table,
              $.column_definitions,
            ),
            seq(
              $.keyword_from,
              $._type,
              optional(choice($.keyword_null, $._not_null)),
            ),
            seq(
              $.keyword_as,
              $.keyword_enum,
              $.enum_elements,
            ),
            seq(
              optional(
                seq(
                  $.keyword_as,
                  $.keyword_range,
                )
              ),
              paren_list(
                $._with_settings
              ),
            ),
          ),
        ),
      ),
    )),

    enum_elements: $ => seq(
      paren_list(field("enum_element", alias($._literal_string, $.literal))),
    ),

    _alter_statement: $ => seq(
      choice(
        $.alter_table,
        $.alter_view,
        $.alter_schema,
        $.alter_type,
        $.alter_index,
        $.alter_database,
        $.alter_role,
        $.alter_sequence,
        $.alter_policy,
        $.alter_procedure,
        $.alter_function,
        $.alter_trigger,
        $.alter_default_privileges,
        $.alter_domain,
        $.alter_routine,
      ),
    ),

    _rename_statement: $ => seq(
      $.keyword_rename,
      choice(
        $.keyword_table,
        $.keyword_tables,
      ),
      optional($._if_exists),
      $.object_reference,
      optional(
        choice(
          $.keyword_nowait,
          seq(
            $.keyword_wait,
            field('timeout', alias($._natural_number, $.literal))
          )
        )
      ),
      $.keyword_to,
      $.object_reference,
      repeat(
        seq(
          ',',
          $._rename_table_names,
        )
      ),
    ),

    _rename_table_names: $ => seq(
      $.object_reference,
      $.keyword_to,
      $.object_reference,
    ),

    alter_table: $ => seq(
      $.keyword_alter,
      optional($.keyword_foreign),
      $.keyword_table,
      optional($._if_exists),
      optional($.keyword_only),
      $.object_reference,
      optional(seq(
        $.keyword_with,
        choice($.keyword_check, $.keyword_nocheck),
      )),
      choice(
        seq(
          $._alter_specifications,
          repeat(
            seq(
              ",",
              choice(
                $._alter_specifications,
                alias($._additional_constraint, $.add_constraint),
                $.system_time_period,
              ),
            )
          )
        ),
        // T-SQL: DROP CONSTRAINT a, b
        seq(
          $.drop_constraint,
          repeat1(seq(',', choice(
            alias($._additional_dropped_constraint, $.drop_constraint),
            alias($._also_dropped_column, $.drop_column),
            alias($._also_dropped_constraint, $.drop_constraint),
          ))),
        ),
        // T-SQL: DROP COLUMN a, b
        seq(
          $.drop_column,
          repeat1(seq(',', choice(
            alias($._additional_dropped_column, $.drop_column),
            alias($._also_dropped_column, $.drop_column),
            alias($._also_dropped_constraint, $.drop_constraint),
          ))),
        ),
        comma_list($._row_security, true),
      ),
    ),

    toggle_trigger_statement: $ => seq(
      choice($.keyword_enable, $.keyword_disable),
      $.keyword_trigger,
      choice($.keyword_all, comma_list(field('name', $.object_reference), true)),
      $.keyword_on,
      choice(
        field('table', $.object_reference),
        $.keyword_database,
        seq($.keyword_all, $.keyword_server),
      ),
    ),

    _partition_selector: $ => seq(
      $.keyword_partition,
      '=',
      choice($.keyword_all, alias($._natural_number, $.literal), $.identifier),
    ),

    // MySQL
    _character_set: $ => prec.right(seq(
      choice(seq($.keyword_character, $.keyword_set), $.keyword_charset),
      optional('='),
      field('character_set', $.identifier),
      optional(seq($.keyword_collate, optional('='), field('collation', $.identifier))),
    )),

    table_action: $ => prec.right(choice(
      seq(
        choice($.keyword_enable, $.keyword_disable),
        $.keyword_trigger,
        choice($.keyword_all, $.keyword_user, comma_list(field('name', $.identifier), true)),
      ),
      seq($.keyword_validate, $.keyword_constraint, field('name', $.identifier)),
      seq(
        $.keyword_drop,
        choice(
          $._primary_key,
          seq(
            choice(seq($.keyword_foreign, $.keyword_key), $.keyword_index, $.keyword_key),
            field('name', $.identifier),
          ),
        ),
      ),
      seq($.keyword_cluster, $.keyword_on, field('name', $.identifier)),
      seq($.keyword_set, paren_list($._storage_parameter, true)),
      seq(
        $.keyword_attach,
        $.keyword_partition,
        field('partition', $.object_reference),
        $._partition_bound,
      ),
      seq(
        $.keyword_detach,
        $.keyword_partition,
        field('partition', $.object_reference),
        optional($.keyword_concurrently),
      ),
      seq(
        $.keyword_replica,
        $.keyword_identity,
        choice(
          $.keyword_full,
          $.keyword_default,
          $.keyword_nothing,
          seq($.keyword_using, $.keyword_index, $.identifier),
        ),
      ),
      seq($.keyword_rebuild, optional($._partition_selector), optional($.storage_parameters)),
      seq($.keyword_add, $.system_time_period),
      seq($.keyword_drop, $.keyword_period, $.keyword_for, $.keyword_system_time),
      seq(optional($.keyword_no), $.keyword_inherit, $.object_reference),
      seq($.keyword_of, field('custom_type', $.object_reference)),
      seq($.keyword_not, $.keyword_of),
      seq(
        $.keyword_rename,
        choice($.keyword_constraint, $.keyword_index, $.keyword_key),
        field('old_name', $.identifier),
        $.keyword_to,
        field('new_name', $.identifier),
      ),
      // MySQL
      seq($.keyword_convert, $.keyword_to, $._character_set),
      seq(optional($.keyword_default), $._character_set),
      seq(field('name', $.identifier), '=', field('value', choice($.identifier, $._literal_string, $.keyword_default))),
      seq($._raw_statement_word, $.keyword_tablespace),
      $.order_by,
      seq(
        $.keyword_switch,
        optional(seq($.keyword_partition, $._expression)),
        $.keyword_to,
        field('target', $.object_reference),
        optional(seq($.keyword_partition, $._expression)),
      ),
      seq($.keyword_auto_increment, optional('='), alias($._natural_number, $.literal)),
      prec.dynamic(1, seq($.keyword_engine, optional('='), $.identifier)),
    )),

    _row_security: $ => seq(
      choice(
        $.keyword_enable,
        $.keyword_disable,
        seq(optional($.keyword_no), $.keyword_force),
      ),
      $.keyword_row,
      $.keyword_level,
      $.keyword_security,
    ),

    _alter_specifications: $ => choice(
      $.add_column,
      $.add_constraint,
      $.drop_constraint,
      $.toggle_constraint,
      $.alter_column,
      $.modify_column,
      $.change_column,
      $.drop_column,
      $.rename_object,
      $.rename_column,
      $.set_schema,
      $.change_ownership,
      $.table_action,
    ),

    toggle_constraint: $ => prec.right(seq(
      choice($.keyword_check, $.keyword_nocheck),
      $.keyword_constraint,
      choice($.keyword_all, comma_list($.identifier, true)),
    )),

    // TODO: optional `keyword_add` is necessary to allow for chained alter statements in t-sql
    // maybe needs refactoring
    add_column: $ => choice(
      seq(
        optional($.keyword_add),
        optional($.keyword_column),
        optional($._if_not_exists),
        $.column_definition,
        optional($.column_position),
      ),
      // MySQL and Oracle
      seq($.keyword_add, optional($.keyword_column), paren_list($.column_definition, true)),
    ),

    _unnamed_constraint: $ => choice(
      $._key_constraint,
      $._primary_key_constraint,
      $._exclude_constraint,
      seq(
        $.keyword_check,
        wrapped_in_parenthesis($._expression),
        optional(choice(
          seq($.keyword_no, $.keyword_inherit),
          seq($.keyword_not, $.keyword_valid),
        )),
      ),
    ),

    add_constraint: $ => choice(
      seq(
        $.keyword_add,
        $.keyword_constraint,
        field('name', $.identifier),
        $.constraint,
      ),
      seq($.keyword_add, alias($._unnamed_constraint, $.constraint)),
      seq(
        $.keyword_add,
        optional(seq($.keyword_constraint, field('name', $.identifier))),
        $.default_constraint,
      ),
    ),

    default_constraint: $ => seq(
      $._default_expression,
      $.keyword_for,
      field('column', $.identifier),
      optional(seq($.keyword_with, $.keyword_values)),
    ),

    _additional_constraint: $ => seq(
      $.keyword_constraint,
      field('name', $.identifier),
      choice($.constraint, $.default_constraint),
    ),

    _additional_dropped_constraint: $ => $.identifier,

    _also_dropped_column: $ => seq($.keyword_column, field('name', $.identifier)),

    _also_dropped_constraint: $ => seq($.keyword_constraint, $.identifier),

    _additional_dropped_column: $ => field('name', choice($._column_name, alias($.keyword_modify, $.identifier))),

    drop_constraint: $ => seq(
      $.keyword_drop,
      $.keyword_constraint,
      optional($._if_exists),
      $.identifier,
      optional($._drop_behavior),
    ),

    alter_column: $ => seq(
      // TODO constraint management
      $.keyword_alter,
      optional(
        $.keyword_column,
      ),
      field('name', $.identifier),
      choice(
        seq(
          choice(
            $.keyword_set,
            $.keyword_drop,
          ),
          $.keyword_not,
          $.keyword_null,
        ),
        seq(
          optional(
            seq(
              $.keyword_set,
              $.keyword_data,
            ),
          ),
          $.keyword_type,
          field('type', $._type),
          optional(seq($.keyword_collate, $._collation)),
          optional(seq($.keyword_using, field('conversion', $._expression))),
        ),
        seq($.keyword_add, $.generated_identity),
        seq(
          field('type', $._type),
          optional(seq($.keyword_collate, $.identifier)),
          optional(choice($.keyword_null, $._not_null)),
        ),
        seq(
          $.keyword_set,
          choice(
            seq(
              $.keyword_statistics,
              field('statistics', $._integer)
            ),
            seq(
              $.keyword_storage,
              choice(
                $.keyword_plain,
                $.keyword_external,
                $.keyword_extended,
                $.keyword_main,
                $.keyword_default,
              ),
            ),
            seq(
              $.keyword_compression,
              field('compression_method', $._identifier)
            ),
            seq(
              paren_list($._key_value_pair, true),
            ),
            seq(
              $.keyword_default,
              $._expression,
            ),
          )
        ),
        seq(
          $.keyword_drop,
          $.keyword_default,
        ),
      ),
    ),

    modify_column: $ => seq(
      $.keyword_modify,
      optional(
        $.keyword_column,
      ),
      optional($._if_exists),
      $.column_definition,
      optional($.column_position),
    ),

    change_column: $ => seq(
      $.keyword_change,
      optional(
        $.keyword_column,
      ),
      optional($._if_exists),
      field('old_name', $.identifier),
      $.column_definition,
      optional($.column_position),
    ),

    column_position: $ => choice(
      $.keyword_first,
      seq(
        $.keyword_after,
        field('col_name', $.identifier),
      ),
    ),

    drop_column: $ => seq(
      $.keyword_drop,
      optional(
        $.keyword_column,
      ),
      optional($._if_exists),
      field('name', $.identifier),
      optional($._drop_behavior),
    ),

    rename_column: $ => seq(
      $.keyword_rename,
      optional(
        $.keyword_column,
      ),
      field('old_name', $.identifier),
      $.keyword_to,
      field('new_name', $.identifier),
    ),

    alter_view: $ => seq(
      $.keyword_alter,
      optional($.keyword_materialized),
      $.keyword_view,
      optional($._if_exists),
      $.object_reference,
      choice(
        // TODO Postgres allows a single "alter column" to set or drop default
        $.rename_object,
        $.rename_column,
        $.set_schema,
        $.change_ownership,
        seq(choice($.keyword_set, $.keyword_reset), paren_list($._storage_parameter, true)),
        seq(
          optional(paren_list($.identifier, true)),
          optional($.function_schema_binding),
          $.keyword_as,
          $.create_query,
        ),
      ),
    ),

    alter_default_privileges: $ => seq(
      $.keyword_alter,
      $.keyword_default,
      $.keyword_privileges,
      optional(seq(
        $.keyword_for,
        choice($.keyword_role, $.keyword_user),
        comma_list(field('role', $.identifier), true),
      )),
      optional(seq(
        $.keyword_in,
        $.keyword_schema,
        comma_list(field('schema', $.identifier), true),
      )),
      $.permission_statement,
    ),

    alter_domain: $ => seq(
      $.keyword_alter,
      $.keyword_domain,
      $.object_reference,
      choice(
        $.rename_object,
        $.set_schema,
        $.change_ownership,
        $.drop_constraint,
        seq($.keyword_add, $.constraint),
        seq($.keyword_set, choice($._not_null, $._default_expression)),
        seq($.keyword_drop, choice($._not_null, $.keyword_default)),
      ),
    ),

    // PostgreSQL: ALTER FUNCTION f(int) OWNER TO x
    alter_routine: $ => seq(
      $.keyword_alter,
      choice($.keyword_function, $.keyword_procedure),
      $.object_reference,
      $.function_arguments,
      choice($.rename_object, $.set_schema, $.change_ownership),
    ),

    alter_schema: $ => seq(
      $.keyword_alter,
      $.keyword_schema,
      $.identifier,
      choice(
        seq(
          choice($.keyword_rename, $.keyword_owner),
          $.keyword_to,
          $.identifier,
        ),
        seq($.keyword_transfer, $.object_reference),
      ),
    ),

    alter_database: $ => prec.right(seq(
      $.keyword_alter,
      $.keyword_database,
      $.identifier,
      optional($.keyword_with),
      choice(
        seq($.rename_object),
        seq($.change_ownership),
        seq(
          $.keyword_reset,
          choice(
            $.keyword_all,
            field("configuration_parameter", $.identifier)
          ),
        ),
        seq(
          $.keyword_set,
          choice(
            seq($.keyword_tablespace, $.identifier),
            $.set_configuration,
            $._tsql_database_option,
          ),
        ),
      ),
    )),

    _tsql_database_option: $ => prec.right(seq(
      $.tsql_option_name,
      optional(choice($.keyword_on, $.keyword_off, $.tsql_option_name)),
      optional(seq($.keyword_with, $.keyword_rollback, $.keyword_immediate)),
    )),

    alter_role: $ => prec.right(seq(
      $.keyword_alter,
      choice(
        $.keyword_role,
        $.keyword_group,
        $.keyword_user,
      ),
      choice($._account, $.keyword_all),
      choice(
        $.rename_object,
        $._account_authentication,
        $.keyword_with,
        seq($.keyword_with, comma_list($._principal_option, true)),
        seq(optional($.keyword_with), repeat1($._role_options)),
        seq(
          optional(seq($.keyword_in, $.keyword_database, $.identifier)),
          choice(
            seq(
              $.keyword_set,
              $.set_configuration,
            ),
            seq(
              $.keyword_reset,
              choice(
                $.keyword_all,
                field("option", $.identifier),
              )),
          ),
        )
      ),
    )),

    set_configuration: $ => seq(
      field("option", $.identifier),
      choice(
        seq($.keyword_from, $.keyword_current),
        seq(
          choice($.keyword_to, "="),
          comma_list(
            choice(
              field("parameter", $.identifier),
              $.literal,
              $.keyword_default,
            ),
            true,
          )
        )
      ),
    ),

    alter_index: $ => seq(
      $.keyword_alter,
      $.keyword_index,
      optional($._if_exists),
      choice($.object_reference, $.keyword_all),
      choice(
        $.rename_object,
        seq($.keyword_attach, $.keyword_partition, $.object_reference),
        seq(
          $.keyword_on,
          $.object_reference,
          choice($.keyword_rebuild, $.keyword_reorganize, $.keyword_disable),
          optional($._partition_selector),
          optional($.storage_parameters),
        ),
        seq(
          $.keyword_alter,
          optional($.keyword_column),
          alias($._natural_number, $.literal),
          $.keyword_set,
          $.keyword_statistics,
          alias($._natural_number, $.literal),
        ),
        seq($.keyword_reset, paren_list($.identifier)),
        seq(
          $.keyword_set,
          choice(
            seq($.keyword_tablespace, $.identifier),
            paren_list(seq($.identifier, '=', field("value", $.literal)))
          ),
        ),
      ),
    ),

    alter_sequence: $ => seq(
      $.keyword_alter,
      $.keyword_sequence,
      optional($._if_exists),
      $.object_reference,
      choice(
        repeat1(
          choice(
            seq($.keyword_as, $._type),
            seq($.keyword_increment, optional($.keyword_by), $.literal),
            seq($.keyword_minvalue, choice($.literal, seq($.keyword_no, $.keyword_minvalue))),
            seq($.keyword_maxvalue, choice($.literal, seq($.keyword_no, $.keyword_maxvalue))),
            seq($.keyword_start, optional($.keyword_with), field("start", alias($._integer, $.literal))),
            seq($.keyword_restart, optional($.keyword_with), field("restart", alias($._integer, $.literal))),
            seq($.keyword_cache, field("cache", alias($._integer, $.literal))),
            seq(optional($.keyword_no), $.keyword_cycle),
            seq($.keyword_owned, $.keyword_by, choice($.keyword_none, $.object_reference)),
          ),
        ),
        $.rename_object,
        $.change_ownership,
        seq(
          $.keyword_set,
          choice(
            choice($.keyword_logged, $.keyword_unlogged),
            seq($.keyword_schema, $.identifier)
          ),
        ),
      ),
    ),

    // Postgres row level security
    alter_policy: $ => prec.right(
      seq(
        $.keyword_alter,
        $.keyword_policy,
        $.object_reference,
        $.keyword_on,
        $.object_reference,
        choice(
          $.rename_object,
          seq(
            optional(
              seq(
                $.keyword_to,
                choice(
                  $.object_reference,
                  $.keyword_public,
                  $.keyword_current_role,
                  $.keyword_current_user,
                  $.keyword_session_user,
                ),
                repeat(
                  seq(
                    ',',
                    choice(
                      $.object_reference,
                      $.keyword_public,
                      $.keyword_current_role,
                      $.keyword_current_user,
                      $.keyword_session_user,
                    ),
                  ),
                ),
              ),
            ),
            optional(
              seq(
                $.keyword_using,
                $.parenthesized_expression,
              ),
            ),
            optional(
              seq(
                $.keyword_with,
                $.keyword_check,
                $.parenthesized_expression,
              ),
            ),
          ),
        ),
      ),
    ),

    alter_type: $ => seq(
      $.keyword_alter,
      $.keyword_type,
      $.object_reference,
      choice(
        $.change_ownership,
        $.set_schema,
        $.rename_object,
        seq(
          $.keyword_rename,
          $.keyword_attribute,
          $.identifier,
          $.keyword_to,
          $.identifier,
          optional($._drop_behavior)
        ),
        seq(
          $.keyword_add,
          $.keyword_value,
          optional($._if_not_exists),
            alias($._single_quote_string,$.literal),
          optional(
            seq(
              choice($.keyword_before, $.keyword_after),
              alias($._single_quote_string,$.literal),
            )
          ),
        ),
        seq(
          $.keyword_rename,
          $.keyword_value,
          alias($._single_quote_string,$.literal),
          $.keyword_to,
          alias($._single_quote_string,$.literal),
        ),
        seq(
          choice(
            seq(
              $.keyword_add,
              $.keyword_attribute,
              $.identifier,
              $._type
            ),
            seq($.keyword_drop,
              $.keyword_attribute,
              optional($._if_exists),
              $.identifier),
            seq(
              $.keyword_alter,
              $.keyword_attribute,
              $.identifier,
              optional(seq($.keyword_set, $.keyword_data)),
              $.keyword_type,
              $._type
            ),
          ),
          optional(seq($.keyword_collate, $.identifier)),
          optional($._drop_behavior)
        )
      ),
    ),

    _drop_behavior: $ => choice(
      $.keyword_cascade,
      $.keyword_restrict,
    ),

    _drop_statement: $ => seq(
      choice(
        $.drop_table,
        $.drop_view,
        $.drop_index,
        $.drop_type,
        $.drop_schema,
        $.drop_database,
        $.drop_role,
        $.drop_sequence,
        $.drop_extension,
        $.drop_function,
        $.drop_procedure,
        $.drop_trigger,
        $.drop_domain,
        $.drop_synonym,
      ),
    ),

    drop_procedure: $ => prec.right(seq(
      $.keyword_drop,
      $.keyword_procedure,
      optional($._if_exists),
      comma_list($.object_reference, true),
      optional($.function_arguments),
      optional($._drop_behavior),
    )),

    drop_trigger: $ => seq(
      $.keyword_drop,
      $.keyword_trigger,
      optional($._if_exists),
      comma_list($.object_reference, true),
      optional(seq($.keyword_on, $.object_reference)),
      optional($._drop_behavior),
    ),

    drop_table: $ => seq(
      $.keyword_drop,
      $.keyword_table,
      optional($._if_exists),
      comma_list($.object_reference, true),
      optional($._drop_behavior),
    ),

    drop_view: $ => seq(
      $.keyword_drop,
      $.keyword_view,
      optional($._if_exists),
      comma_list($.object_reference, true),
      optional($._drop_behavior),
    ),

    drop_schema: $ => seq(
      $.keyword_drop,
      $.keyword_schema,
      optional($._if_exists),
      $.identifier,
      optional($._drop_behavior)
    ),

    drop_database: $ => prec.right(seq(
      $.keyword_drop,
      $.keyword_database,
      optional($._if_exists),
      $.identifier,
      optional($.keyword_with),
      optional($.keyword_force),
    )),

    drop_role: $ => prec.right(seq(
      $.keyword_drop,
      choice(
        $.keyword_group,
        $.keyword_role,
        $.keyword_user,
        $.keyword_login,
      ),
      optional($._if_exists),
      comma_list($._account, true),
    )),

    drop_domain: $ => seq(
      $.keyword_drop,
      $.keyword_domain,
      optional($._if_exists),
      comma_list($.object_reference, true),
      optional($._drop_behavior),
    ),

    drop_synonym: $ => seq(
      $.keyword_drop,
      $.keyword_synonym,
      optional($._if_exists),
      $.object_reference,
    ),

    drop_type: $ => seq(
      $.keyword_drop,
      $.keyword_type,
      optional($._if_exists),
      comma_list($.object_reference, true),
      optional($._drop_behavior),
    ),

    drop_sequence: $ => seq(
      $.keyword_drop,
      $.keyword_sequence,
      optional($._if_exists),
      comma_list($.object_reference, true),
      optional($._drop_behavior),
    ),

    drop_index: $ => prec.right(seq(
      $.keyword_drop,
      $.keyword_index,
      optional($.keyword_concurrently),
      optional($._if_exists),
      comma_list(
        seq(
          optional(seq(field('schema', $.identifier), $._dot)),
          field("name", $.identifier),
        ),
        true,
      ),
      optional($._drop_behavior),
      optional(
        seq(
            $.keyword_on,
            $.object_reference,
        ),
      ),
      optional($.storage_parameters),
    )),

    drop_extension: $ => seq(
      $.keyword_drop,
      $.keyword_extension,
      optional($._if_exists),
      comma_list($.identifier, true),
      optional(choice($.keyword_cascade, $.keyword_restrict)),
    ),

    drop_function: $ => seq(
      $.keyword_drop,
      $.keyword_function,
      optional($._if_exists),
      comma_list(
        seq($.object_reference, optional($.function_arguments)),
        true,
      ),
      optional($._drop_behavior),
    ),

    rename_object: $ => seq(
      $.keyword_rename,
      $.keyword_to,
      $.object_reference,
    ),

    set_schema: $ => seq(
      $.keyword_set,
      $.keyword_schema,
      field('schema', $.identifier),
    ),

    change_ownership: $ => seq(
      $.keyword_owner,
      $.keyword_to,
      choice($.identifier, alias($.parameter, $.identifier)),
    ),

    object_id: $ => prec(2, seq(
      $.keyword_object_id,
      wrapped_in_parenthesis(
        seq(
          alias($._literal_string, $.literal),
          optional(
            seq(
              ',',
              alias($._literal_string, $.literal),
            ),
          ),
        ),
      ),
    )),

    object_reference: $ => choice(
      seq(
        field('server', $.identifier),
        $._dot,
        field('database', $.identifier),
        $._dot,
        field('schema', $.identifier),
        $._dot,
        field('name', $.identifier),
      ),
      seq(
        field('database', $.identifier),
        $._dot,
        field('schema', $.identifier),
        $._dot,
        field('name', $.identifier),
      ),
      seq(
        field('database', $.identifier),
        $._dot,
        $._dot,
        field('name', $.identifier),
      ),
      seq(
        field('schema', choice($.identifier, alias($.parameter, $.identifier))),
        $._dot,
        field('name', $.identifier),
      ),
      field('name', $.identifier),
    ),

    _copy_statement: $ => prec.right(seq(
      $.keyword_copy,
      choice(
        seq($.object_reference, optional($._column_list)),
        $.subquery,
      ),
      choice(
        seq(
          choice($.keyword_from, $.keyword_to),
          choice(
            $.identifier,
            alias($._literal_string, "filename"),
            seq($.keyword_program, alias($._literal_string, "command")),
          ),
          optional($._copy_options),
          optional($.where),
        ),
        seq($.keyword_to, $.keyword_stdin, optional($._copy_options)),
        seq(
          $.keyword_from,
          $.keyword_stdin,
          optional($._copy_options),
          optional($.where),
          optional($.copy_data),
        ),
      ),
    )),

    _copy_options: $ => seq(
      optional($.keyword_with),
      choice(
        wrapped_in_parenthesis(seq(
          $._copy_option,
          repeat(seq(optional(','), $._copy_option)),
        )),
        // The form without parentheses: WITH CSV HEADER DELIMITER AS ','
        repeat1(choice(
          $.keyword_csv,
          $.keyword_binary,
          $.keyword_header,
          seq(
            choice($.keyword_delimiter, $.keyword_null, $.keyword_quote, $.keyword_escape, $.keyword_encoding),
            optional($.keyword_as),
            alias($._literal_string, $.literal),
          ),
          seq(
            $.keyword_force,
            choice($.keyword_quote, seq(optional($.keyword_not), $.keyword_null)),
            choice(comma_list($.identifier, true), '*'),
          ),
        )),
      ),
    ),

    _copy_option: $ => prec.right(choice(
      seq(
        $.keyword_format,
        choice($.keyword_csv, $.keyword_binary, $.keyword_text, alias($._single_quote_string, $.literal), $.identifier),
      ),
      seq(
        choice($.keyword_freeze, $.keyword_header),
        optional(choice($.keyword_true, $.keyword_false, $.keyword_match)),
      ),
      seq(
        choice(
          $.keyword_delimiter,
          $.keyword_null,
          $.keyword_default,
          $.keyword_escape,
          $.keyword_quote,
          $.keyword_encoding,
        ),
        alias($._literal_string, $.identifier),
      ),
      seq(
        choice(
          $.keyword_force_null,
          $.keyword_force_not_null,
          $.keyword_force_quote,
        ),
        choice($._column_list, '*'),
      ),
      seq($.identifier, optional(choice($.identifier, alias($._literal_string, $.literal), alias($._natural_number, $.literal)))),
    )),

    _insert_statement: $ => seq(
      $.insert,
      optional($.returning),
    ),

    insert: $ => seq(
      choice(
        $.keyword_insert,
        $.keyword_replace
      ),
      optional($._sqlite_conflict_action),
      repeat($._insert_modifier),
      optional($._insert_into),
      $.object_reference,
      repeat($._insert_target_option),
      // TODO we need a test for `insert...set`
      choice(
        $._insert_values,
        $._set_values,
        seq(optional(alias($._target_columns, $.list)), $.execute_statement),
      ),
      optional($._insert_conflict),
    ),

    _insert_modifier: $ => choice(
      $.keyword_low_priority,
      $.keyword_delayed,
      $.keyword_high_priority,
      $.keyword_ignore,
      // T-SQL
      $.top_clause,
    ),

    _insert_into: $ => choice(
      $.keyword_into,
      $.keyword_overwrite, // Spark SQL
    ),

    _insert_target_option: $ => choice(
      $.table_hint,
      $.table_partition, // Spark SQL
      seq(
        $.keyword_as,
        field('alias', $.identifier)
      ),
    ),

    _insert_conflict: $ => choice(
      $._on_conflict,
      $._on_duplicate_key_update,
    ),

    _sqlite_conflict_action: $ => seq(
      $.keyword_or,
      choice(
        $.keyword_ignore,
        $.keyword_replace,
        $.keyword_rollback,
        $.keyword_abort,
        $.keyword_fail,
      ),
    ),

    _on_conflict: $ => seq(
      $.keyword_on,
      $.keyword_conflict,
      optional(choice(
        seq($.index_fields, optional($.where)),
        seq($.keyword_on, $.keyword_constraint, field('constraint', $.identifier)),
      )),
      seq(
        $.keyword_do,
        choice(
          $.keyword_nothing,
          seq(
            $.keyword_update,
            $._set_values,
            optional($.where),
          ),
        ),
      ),
    ),

    _on_duplicate_key_update: $ => seq(
      $.keyword_on,
      $.keyword_duplicate,
      $.keyword_key,
      $.keyword_update,
      $.assignment_list,
    ),

    assignment_list: $ => seq(
      $.assignment,
      repeat(seq(',', $.assignment)),
    ),

    _target_columns: $ => paren_list(alias($._target_column, $.column), true),

    // PostgreSQL: `address.city` and `tags[1]`
    _target_column: $ => seq(
      $._column,
      repeat(choice(seq($._dot, field('attribute', $.identifier)), $._target_subscript)),
    ),

    _insert_values: $ => seq(
      optional(alias($._target_columns, $.list)),
      optional(seq(
        $.keyword_overriding,
        choice($.keyword_system, $.keyword_user),
        $.keyword_value,
      )),
      optional($.tsql_output_clause),
      choice(
        seq(
          $.keyword_values,
          comma_list($.list, true),
        ),
        seq($.keyword_default, $.keyword_values),
        $._dml_read,
        $._values_subquery,
      ),
    ),

    tsql_output_clause: $ => prec.right(seq(
      $.keyword_output,
      comma_list($.term, true),
      optional(choice(
        seq(
          $.keyword_into,
          $.object_reference,
          optional(alias($._column_list, $.list)),
        ),
        $._into_clause,
      )),
    )),

    _set_values: $ => seq(
      $.keyword_set,
      comma_list(
        choice($.assignment, alias($._row_assignment, $.assignment), $.invocation),
        true,
      ),
    ),

    _row_assignment: $ => seq(
      field('left', alias($._column_list, $.list)),
      '=',
      field('right', $._expression),
    ),

    _column_list: $ => paren_list(alias($._column, $.column), true),
    _column: $ => choice(
      $.identifier,
      alias($._literal_string, $.literal),
    ),

    _update_statement: $ => seq(
      $.update,
      optional($.returning),
    ),

    _merge_statement: $=> seq(
      $.keyword_merge,
      optional($.keyword_into),
      $.object_reference,
      optional($.table_hint),
      optional($._alias),
      $.keyword_using,
      choice(
        $.subquery,
        $.object_reference
      ),
      optional($._alias),
      $.keyword_on,
      optional_parenthesis(field("predicate", $._expression)),
      repeat1($.when_clause),
      optional($.tsql_output_clause),
    ),

    merge_statement: $ => seq(
      $.keyword_merge,
      optional($.keyword_into),
      field('target', $.object_reference),
      optional($.table_hint),
      optional(seq(
        optional($.keyword_as),
        field('target_alias', $.identifier),
      )),
      $.keyword_using,
      field('source', $.merge_values_source),
      $.keyword_on,
      field('predicate', $._expression),
      repeat1($.when_clause),
      optional($.tsql_output_clause),
    ),

    merge_values_source: $ => seq(
      $._open_paren,
      $.values,
      $._close_paren,
      optional($.keyword_as),
      field('source_alias', $.identifier),
      field('columns', alias($._column_list, $.list)),
    ),

    when_clause: $ => prec.left(seq(
      $.keyword_when,
      optional($.keyword_not),
      $.keyword_matched,
      optional(seq($.keyword_by, choice($.keyword_target, $.keyword_source))),
      optional(
        seq(
          $.keyword_and,
          optional_parenthesis(field("predicate", $._expression))
        )
      ),
      $.keyword_then,
      choice(
        seq(
          choice(
            $.keyword_delete,
            seq($.keyword_update, $._set_values),
          ),
          optional($.where),
        ),
        seq($.keyword_insert, $._insert_values),
        // PostgreSQL
        seq($.keyword_do, $.keyword_nothing),
      )
    )),

    _optimize_statement: $ => choice(
      $._compute_stats,
      $._vacuum_table,
      $._optimize_table,
    ),

    // Compute stats for Impala and Hive
    _compute_stats: $ => prec.left(choice(
      // Hive
      seq(
        $.keyword_analyze,
        $.keyword_table,
        $.object_reference,
        optional($._partition_spec),
        $.keyword_compute,
        $.keyword_statistics,
        optional(
          seq(
            $.keyword_for,
            $.keyword_columns
          )
        ),
        optional(
          seq(
            $.keyword_cache,
            $.keyword_metadata
          )
        ),
        optional($.keyword_noscan),
      ),
      // Impala
      seq(
        $.keyword_compute,
        optional(
          $.keyword_incremental,
        ),
        $.keyword_stats,
        $.object_reference,
        optional(
          choice(
            paren_list(repeat1($.field)),
            $._partition_spec,
          )
        )
      ),
    )),

    _optimize_table: $ => choice(
      // Athena/Iceberg
      seq(
        $.keyword_optimize,
        $.object_reference,
        $.keyword_rewrite,
        $.keyword_data,
        $.keyword_using,
        $.keyword_bin_pack,
        optional(
          $.where,
        )
      ),
      // MariaDB Optimize
      seq(
        $.keyword_optimize,
        optional(
          choice(
            $.keyword_local,
            //$.keyword_no_write_to_binlog,
          )
        ),
        $.keyword_table,
        $.object_reference,
        repeat(seq(',', $.object_reference)),
      ),
    ),

    _vacuum_table: $ => prec.right(seq(
      $.keyword_vacuum,
      optional(choice(
        repeat1($._vacuum_option),
        paren_list(choice(
          $._vacuum_option,
          seq(
            field('option', $.identifier),
            optional(choice($.keyword_true, $.keyword_false, $.keyword_on, $.keyword_off, $.identifier, $.literal)),
          ),
        ), true),
      )),
      optional(seq(
        $.object_reference,
        optional(paren_list($.field)),
      )),
      // SQLite
      optional(choice(seq($.keyword_into, alias($._literal_string, $.literal)), $._into_clause)),
    )),

    _vacuum_option: $ => choice(
      seq($.keyword_full, optional(choice($.keyword_true, $.keyword_false))),
      seq($.keyword_parallel, optional(choice($.keyword_true, $.keyword_false))),
      $.keyword_verbose,
      $.keyword_freeze,
      seq($.keyword_analyze, optional(choice($.keyword_true, $.keyword_false))),
      // seq($.keyword_freeze, choice($.keyword_true, $.keyword_false)),
      // seq($.keyword_skip_locked, choice($.keyword_true, $.keyword_false)),
      // seq($.keyword_truncate, choice($.keyword_true, $.keyword_false)),
      // seq($.keyword_disable_page_skipping, choice($.keyword_true, $.keyword_false)),
      // seq($.keyword_process_toast, choice($.keyword_true, $.keyword_false)),
      // seq($.keyword_index_cleanup, choice($.keyword_auto, $.keyword_on, $.keyword_off)),
    ),

    // TODO: this does not account for partitions specs like
    // (partcol1='2022-01-01', hr=11)
    // the second argument is not a $.table_option
    _partition_spec: $ => seq(
      $.keyword_partition,
      paren_list($.table_option, true),
    ),

    update: $ => seq(
      $.keyword_update,
      optional($._sqlite_conflict_action),
      // MySQL
      repeat(choice($.keyword_low_priority, $.keyword_ignore)),
      optional($.keyword_only),
      optional($.top_clause),
      choice(
        $._mysql_update_statement,
        $._postgres_update_statement,
      ),
    ),

    _mysql_update_statement: $ => prec(0,
      seq(
        comma_list($._update_target, true),
        repeat($.join),
        $._set_values,
        optional($.tsql_output_clause),
        optional($.where),
      ),
    ),

    // `UPDATE STATISTICS t` is a T-SQL statement, but a table can have this name.
    _statistics_relation: $ => prec.dynamic(1, seq(
      alias($._statistics_reference, $.object_reference),
      optional($._alias),
    )),

    _statistics_reference: $ => field('name', alias($.keyword_statistics, $.identifier)),

    _update_target: $ => seq(
      choice($.relation, alias($._statistics_relation, $.relation)),
      optional($.table_hint),
    ),

    _postgres_update_statement: $ => prec(1,
      seq(
        $._update_target,
        $._set_values,
        optional($.tsql_output_clause),
        optional($.from),
      ),
    ),

    storage_location: $ => prec.right(
        seq(
            $.keyword_location,
            field('path', alias($._literal_string, $.literal)),
            optional(
                seq(
                    $.keyword_cached,
                    $.keyword_in,
                    field('pool', alias($._literal_string, $.literal)),
                    optional(
                        choice(
                            $.keyword_uncached,
                            seq(
                                $.keyword_with,
                                $.keyword_replication,
                                '=',
                                field('value', alias($._natural_number, $.literal)),
                            ),
                        ),
                    ),
                )
            )
        ),
    ),

    row_format: $ => seq(
        $.keyword_row,
        $.keyword_format,
        $.keyword_delimited,
        optional(
            seq(
                $.keyword_fields,
                $.keyword_terminated,
                $.keyword_by,
                field('fields_terminated_char', alias($._literal_string, $.literal)),
                optional(
                    seq(
                        $.keyword_escaped,
                        $.keyword_by,
                        field('escaped_char', alias($._literal_string, $.literal)),
                    )
                )
            )
        ),
        optional(
            seq(
                $.keyword_lines,
                $.keyword_terminated,
                $.keyword_by,
                field('row_terminated_char', alias($._literal_string, $.literal)),
            )
        )
    ),

    table_sort: $ => seq(
        $.keyword_sort,
        $.keyword_by,
        paren_list($.identifier, true),
    ),

    table_partition: $ => choice(
      // PostgreSQL and MySQL
      prec.right(seq(
        $.keyword_partition,
        $.keyword_by,
        choice($.keyword_range, $.keyword_hash, $.keyword_list),
        paren_list(choice($.identifier, $.invocation), true),
        optional(seq($.keyword_partitions, alias($._natural_number, $.literal))),
        optional(paren_list($.partition_definition, true)),
      )),
      seq(
        choice(
          // Hive
          seq($.keyword_partitioned, $.keyword_by),
          // Spark SQL
          $.keyword_partition,
        ),
        choice(
          prec(1, paren_list($.identifier)), // Impala (CTAS)
          $.column_definitions, // Impala and Hive external tables
          paren_list($._key_value_pair, true), // Spark SQL
        ),
      ),
    ),

    partition_definition: $ => seq(
      $.keyword_partition,
      field('name', $.identifier),
      $.keyword_values,
      choice(
        seq($.keyword_less, $.keyword_than, choice($.list, $.identifier)),
        seq($.keyword_in, $.list),
      ),
      repeat($.table_option),
    ),

    _key_value_pair: $ => seq(
      field('key',$.identifier),
      '=',
      field('value', alias($._literal_string, $.literal)),
    ),

    stored_as: $ => seq(
        $.keyword_stored,
        $.keyword_as,
        choice(
            $.keyword_parquet,
            $.keyword_csv,
            $.keyword_sequencefile,
            $.keyword_textfile,
            $.keyword_rcfile,
            $.keyword_orc,
            $.keyword_avro,
            $.keyword_jsonfile,
        ),
    ),

    _target_subscript: $ => seq(
      '[',
      choice(
        field('index', $._expression),
        seq(optional(field('lower', $._expression)), ':', optional(field('upper', $._expression))),
      ),
      ']',
    ),

    assignment: $ => seq(
      field('left',
        alias(
          $._qualified_field,
          $.field,
        ),
      ),
      repeat($._target_subscript),
      choice('=', $.tsql_compound_assignment_operator),
      field('right', $._expression),
    ),

    table_option: $ => prec.right(choice(
      seq(
        optional($.keyword_default),
        $.keyword_character,
        $.keyword_set,
        optional('='),
        $.identifier,
      ),
      seq($.keyword_collate, optional('='), $.identifier),
      seq($.keyword_comment, optional('='), alias($._literal_string, $.literal)),
      seq($.keyword_auto_increment, '=', alias($._natural_number, $.literal)),
      field('name', $.keyword_default),
      seq(
        field('name', choice($.keyword_engine, $.identifier, $._literal_string)),
        '=',
        field('value', choice($.identifier, $._literal_string)),
      ),
    )),

    column_definitions: $ => seq(
      $._open_paren,
      choice(
        seq(
          comma_list(choice($.column_definition, alias($._untyped_column, $.column_definition), $.like_clause), true),
          optional($.constraints),
        ),
        alias($._leading_constraints, $.constraints),
      ),
      $._close_paren,
    ),

    // PostgreSQL
    like_clause: $ => seq(
      $.keyword_like,
      $.object_reference,
      repeat(seq(
        choice($.keyword_including, $.keyword_excluding),
        choice($.keyword_all, field('option', $.identifier)),
      )),
    ),

    // These words also start a table constraint.
    _column_name: $ => choice(
      $._column,
      alias($.keyword_key, $.identifier),
      alias($.keyword_index, $.identifier),
      alias($.keyword_fulltext, $.identifier),
      alias($.keyword_spatial, $.identifier),
      alias($.keyword_period, $.identifier),
      alias($.keyword_exclude, $.identifier),
      alias($.keyword_enable, $.identifier),
      alias($.keyword_disable, $.identifier),
      alias($.keyword_engine, $.identifier),
      alias($.keyword_cluster, $.identifier),
      alias($.keyword_replica, $.identifier),
      alias($.keyword_rebuild, $.identifier),
      alias($.keyword_switch, $.identifier),
      alias($.keyword_attach, $.identifier),
      alias($.keyword_detach, $.identifier),
      alias($.keyword_validate, $.identifier),
      alias($.keyword_owner, $.identifier),
      alias($.keyword_rename, $.identifier),
      alias($.keyword_convert, $.identifier),
      alias($.keyword_inherit, $.identifier),
    ),

    column_definition: $ => prec.right(choice(
      seq(
        field('name', $._column_name),
        field('type', $._type),
        repeat($._column_constraint),
      ),
      seq(
        field('name', $._column_name),
        $.keyword_as,
        field('expression', $._expression),
        optional($.keyword_persisted),
        optional(choice($.keyword_null, $._not_null)),
      ),
    )),

    // SQLite
    _untyped_column: $ => prec.right(seq(
      field('name', $._column),
      repeat($._untyped_column_constraint),
    )),

    _column_comment: $ => seq(
      $.keyword_comment,
      alias($._literal_string, $.literal)
    ),

    _untyped_column_constraint: $ => choice(
      $.keyword_null,
      $._not_null,
      $._column_key,
      $.keyword_auto_increment,
      // PostgreSQL: a column of a typed table
      seq($.keyword_with, $.keyword_options),
      $.named_column_constraint,
      $._default_expression,
      $._references_clause,
      $._check_constraint,
      seq($.keyword_collate, field('collation', $._collation)),
    ),

    // T-SQL: an index in a column definition
    column_index: $ => prec.right(seq(
      $.keyword_index,
      field('name', $.identifier),
      optional($.keyword_unique),
      optional(choice($.keyword_clustered, $.keyword_nonclustered)),
      optional($.storage_parameters),
    )),

    _column_constraint: $ => prec.right(choice(
      choice(
        $.keyword_null,
        $._not_null,
      ),
      $._references_clause,
      // MySQL
      seq($.keyword_on, $.keyword_update, choice($._current_timestamp, $.invocation)),
      // SQLite
      $._conflict_clause,
      seq(
        $.keyword_masked,
        $.keyword_with,
        $._open_paren,
        $.keyword_function,
        '=',
        alias($._literal_string, $.literal),
        $._close_paren,
      ),
      $._default_expression,
      $._column_key,
      seq($.keyword_not, $.keyword_for, $.keyword_replication),
      $.keyword_rowguidcol,
      // T-SQL: the default also fills the rows that exist
      seq($.keyword_with, $.keyword_values),
      $.column_index,
      $.keyword_sparse,
      seq($.keyword_encrypted, $.storage_parameters),
      $.named_column_constraint,
      $.keyword_auto_increment,
      seq($.keyword_collate, field('collation', $._collation)),
      seq(
        choice(seq($.keyword_character, $.keyword_set), $.keyword_charset),
        field('character_set', $.identifier),
      ),
      $.identity_clause,
      $.direction,
      $._column_comment,
      $._check_constraint,
      $.temporal_column_generation,
      $.generated_identity,
      seq(
        optional(seq($.keyword_generated, $.keyword_always)),
        $.keyword_as,
        $._expression,
      ),
      choice(
        $.keyword_stored,
        $.keyword_virtual,
      ),
    )),

    _column_key: $ => prec.right(seq(
      choice(
        $._primary_key,
        seq($.keyword_unique, optional(choice($.keyword_clustered, $.keyword_nonclustered))),
      ),
      optional($.keyword_hash),
      optional(choice($._index_options, $._conflict_clause)),
    )),

    // SQLite
    _conflict_clause: $ => seq(
      $.keyword_on,
      $.keyword_conflict,
      choice(
        $.keyword_rollback,
        $.keyword_abort,
        $.keyword_fail,
        $.keyword_ignore,
        $.keyword_replace,
      ),
    ),

    named_column_constraint: $ => seq(
      $.keyword_constraint,
      field('name', $.identifier),
      choice(
        $._column_key,
        $._default_expression,
        $.keyword_null,
        $._not_null,
        $._references_clause,
        seq($.keyword_check, wrapped_in_parenthesis($._expression)),
      ),
    ),

    temporal_column_generation: $ => seq(
      $.keyword_generated,
      $.keyword_always,
      $.keyword_as,
      $.keyword_row,
      choice($.keyword_start, $.keyword_end),
      optional($.keyword_hidden),
    ),

    // PostgreSQL
    generated_identity: $ => prec.right(seq(
      $.keyword_generated,
      choice($.keyword_always, seq($.keyword_by, $.keyword_default)),
      $.keyword_as,
      $.keyword_identity,
      optional(seq($._open_paren, repeat1($._sequence_option), $._close_paren)),
    )),

    identity_clause: $ => prec.right(seq(
      $.keyword_identity,
      optional(seq(
        '(',
        field('seed', $.identity_integer),
        ',',
        field('increment', $.identity_integer),
        ')',
      )),
    )),

    identity_integer: _ => /[+-]?\d+/,

    _table_check_constraint: $ => prec.right(seq(
      $._check_constraint,
      optional(seq($.keyword_not, $.keyword_valid)),
    )),

    _check_constraint: $ => seq(
      optional(
        seq(
          $.keyword_constraint,
          $.literal
        )
      ),
      $.keyword_check,
      wrapped_in_parenthesis($._expression),
      optional(seq($.keyword_no, $.keyword_inherit)),
    ),

    _default_expression: $ => seq(
      $.keyword_default,
      choice(
        prec(10, seq($._open_paren, $.next_value_expression, $._close_paren)),
        prec(8, seq($._open_paren, $._expression, $._close_paren)),
        $.next_value_expression,
        $._inner_default_expression,
        alias($._default_arithmetic, $.binary_expression),
      ),
    ),
    // The operand set stays small so that `DEFAULT 1 NOT NULL` does not read
    // `NOT` as an operator.
    _default_arithmetic: $ => prec.left(seq(
      field('left', choice(
        $._inner_default_expression,
        alias($._default_arithmetic, $.binary_expression),
      )),
      field('operator', choice('+', '-', '*', '/')),
      field('right', $._inner_default_expression),
    )),

    _current_timestamp: $ => prec.right(seq(
      $.keyword_current_timestamp,
      optional(seq($._open_paren, optional(alias($._natural_number, $.literal)), $._close_paren)),
    )),

    _inner_default_expression: $ => prec(2, choice(
        $.literal,
        $.interval,
        $.cast,
        $.unary_expression,
        $.array,
        $.invocation,
        $._current_timestamp,
        alias($.implicit_cast, $.cast),
    )),

    // A table can start with its constraints.
    _leading_constraints: $ => seq(
      $.constraint,
      repeat(seq(',', choice($.constraint, $.system_time_period, $.column_definition))),
    ),

    constraints: $ => seq(
      ',',
      choice($.constraint, $.system_time_period),
      // A column can follow a constraint.
      repeat(seq(',', choice($.constraint, $.system_time_period, $.column_definition))),
    ),

    system_time_period: $ => seq(
      $.keyword_period,
      $.keyword_for,
      $.keyword_system_time,
      paren_list($.identifier, true),
    ),

    constraint: $ => choice(
      $._constraint_literal,
      $._key_constraint,
      $._primary_key_constraint,
      $._table_check_constraint,
      $._exclude_constraint,
      $._index_constraint,
    ),

    // PostgreSQL
    _index_constraint: $ => seq(
      choice($._primary_key, $.keyword_unique),
      $.keyword_using,
      $.keyword_index,
      field('index_name', $.identifier),
    ),

    _constraint_literal: $ => prec.right(seq(
      $.keyword_constraint,
      field('name', $.identifier),
      choice(
        seq(
          $._primary_key,
          optional($.keyword_hash),
          $.ordered_columns,
          optional($._index_options),
        ),
        $._key_constraint,
        $._index_constraint,
        $._exclude_constraint,
        seq(
          $._table_check_constraint
        )
      )
    )),

    _primary_key_constraint: $ => prec.right(seq(
      $._primary_key,
      optional($.keyword_hash),
      $.ordered_columns,
      optional($._index_options),
    )),

    _index_comment: $ => seq($.keyword_comment, optional('='), alias($._literal_string, $.literal)),

    _index_options: $ => prec.right(choice(
      seq($.storage_parameters, optional($.filegroup_clause)),
      $.filegroup_clause,
      // MySQL
      seq($.keyword_using, choice($.keyword_btree, $.keyword_hash), optional($._index_comment)),
      $._index_comment,
    )),

    // PostgreSQL
    _exclude_constraint: $ => prec.right(seq(
      $.keyword_exclude,
      optional(seq($.keyword_using, $._index_method)),
      $._open_paren,
      comma_list(seq(alias($._index_field, $.field), $.keyword_with, choice('=', '<>', '<', '>', $.op_other)), true),
      $._close_paren,
      optional($._index_options),
      optional(seq($.keyword_where, wrapped_in_parenthesis($._expression))),
    )),

    // T-SQL
    _inline_index_tail: $ => prec.right(choice(
      seq($.covering_columns, optional($.where), optional($._index_options)),
      seq($.where, optional($._index_options)),
    )),

    _key_constraint: $ => prec.dynamic(1, prec.right(seq(
      choice(
        seq(
          $.keyword_unique,
          optional(
            choice(
              $.keyword_index,
              $.keyword_key,
              seq($.keyword_nulls, optional($.keyword_not), $.keyword_distinct),
            ),
          ),
        ),
        seq(optional($.keyword_foreign), $.keyword_key, optional($._if_not_exists)),
        $.keyword_index,
        seq(
          choice($.keyword_fulltext, $.keyword_spatial),
          choice($.keyword_index, $.keyword_key),
        ),
      ),
      optional(field('name', choice($.identifier, $._type_word_name))),
      optional($.keyword_unique),
      optional(choice($.keyword_clustered, $.keyword_nonclustered)),
      choice(
        seq(optional($.keyword_hash), $.ordered_columns),
        // T-SQL
        seq($.keyword_columnstore, optional($.ordered_columns)),
      ),
      optional(choice($._index_options, $._inline_index_tail)),
      optional(seq(
        $._references_clause,
        optional(seq($.keyword_not, choice(seq($.keyword_for, $.keyword_replication), $.keyword_valid))),
      )),
    ))),

    _match_type: $ => choice($.keyword_full, $._partial_match),

    _partial_match: _ => make_keyword_choice('partial', 'simple'),

    _references_clause: $ => prec.right(seq(
      $.keyword_references,
      $.object_reference,
      optional(paren_list($.identifier, true)),
      repeat(choice(
        $.keyword_deferrable,
        seq($.keyword_match, $._match_type),
        seq($.keyword_initially, choice($.keyword_deferred, $.keyword_immediate)),
        seq(
          $.keyword_on,
          choice($.keyword_delete, $.keyword_update),
          choice(
            seq($.keyword_no, $.keyword_action),
            $.keyword_restrict,
            $.keyword_cascade,
            seq(
              $.keyword_set,
              choice($.keyword_null, $.keyword_default),
                optional(paren_list($.identifier, true))
            ),
          ),
        ),
      )),
    )),

    ordered_columns: $ => paren_list(alias($.ordered_column, $.column), true),

    ordered_column: $ => seq(
      field('name', $._column),
      // MySQL: the length of an index prefix
      optional(wrapped_in_parenthesis(field('length', alias($._natural_number, $.literal)))),
      optional($.direction),
    ),

    all_fields: $ => choice(
      seq(optional(seq($.object_reference, $._dot)), '*'),
      // PostgreSQL: (f(x)).*
      seq($.parenthesized_expression, $._dot, '*'),
    ),


    // `?1`, `$1`, `$action`, `:x`, and the psql forms `:'x'` and `:"x"`.
    parameter: _ => token(choice(
      /\?[0-9]*/,
      /\$[0-9]+/,
      /\$[aA][cC][tT][iI][oO][nN]/,
      /:[A-Za-z_][A-Za-z0-9_]*/,
      /:'[^'\n]*'/,
      /:"[^"\n]*"/,
    )),

    case: $ => seq($.keyword_case, $._case_branches, $.keyword_end),

    // MySQL: `@row := @row + 1` inside another expression
    _value: $ => choice(
      $._expression,
      alias($._compound_variable_assignment, $.binary_expression),
    ),

    _case_branches: $ => seq(
      // simplified CASE x WHEN
      optional($._expression),
      repeat1(seq($.keyword_when, $._value, $.keyword_then, $._value)),
      optional(seq($.keyword_else, $._value)),
    ),

    field: $ => field('name', $.identifier),

    _qualified_field: $ => seq(
      optional(
        seq(
          optional_parenthesis($.object_reference),
          $._dot,
        ),
      ),
      field('name', choice(
        $.identifier,
        alias($.keyword_object_id, $.identifier),
        alias($.keyword_interval, $.identifier),
        alias($.keyword_current, $.identifier),
      )),
    ),

    implicit_cast: $ => seq(
      $._expression,
      '::',
      $._type,
    ),

    // Postgres syntax for intervals
    interval: $ => seq(
        $.keyword_interval,
        choice(
          $._literal_string,
          // MySQL
          seq(
            choice(alias($._integer, $.literal), $.parameter, $.parenthesized_expression),
            field('unit', $.identifier),
          ),
        ),
    ),

    cast: $ => seq(
      field('name', $.keyword_cast),
      wrapped_in_parenthesis($._cast_argument),
    ),

    _cast_argument: $ => seq(
      field('parameter', $._expression),
      $.keyword_as,
      choice(seq($._type, optional($._character_set)), seq(choice($.keyword_unsigned, $.keyword_signed), optional($.identifier))),
    ),

    filter_expression : $ => seq(
      $.keyword_filter,
      wrapped_in_parenthesis($.where),
    ),



    _trim_word_term: $ => field('value', alias($._trim_word_field, $.field)),

    _trim_word_field: $ => field('name', choice(
      alias($.keyword_both, $.identifier),
      alias($.keyword_leading, $.identifier),
      alias($.keyword_trailing, $.identifier),
    )),

    _argument: $ => choice(
      seq(
        optional($.keyword_distinct),
        field('parameter', $.term),
        optional(choice(
          seq($.order_by, optional($._group_tail)),
          $._group_tail,
          $._argument_tail,
        )),
      ),
      seq($.keyword_variadic, field('parameter', $._expression)),
      // T-SQL: a column named `leading`
      field('parameter', alias($._trim_word_term, $.term)),
    ),

    // MySQL: GROUP_CONCAT(a SEPARATOR ',')
    _group_tail: $ => choice(
      seq($.keyword_separator, alias($._literal_string, $.literal), optional($.limit)),
      $.limit,
    ),

    _argument_tail: $ => choice(
      // OVERLAY(a PLACING b FROM 1 FOR 2)
      seq(
        $.keyword_placing,
        $._expression,
        $.keyword_from,
        $._expression,
        optional(seq($.keyword_for, $._expression)),
      ),
      // MySQL: CONVERT(a USING utf8)
      seq($.keyword_using, $.identifier),
      // JSON_OBJECT('a': b, 'c' VALUE d NULL ON NULL)
      seq(
        choice(':', $.keyword_value),
        field('value', $._expression),
        optional(seq(choice($.keyword_null, $.keyword_absent), $.keyword_on, $.keyword_null)),
      ),
    ),

    // EXTRACT(year FROM a), SUBSTRING(a FROM 1 FOR 2)
    _unit_argument: $ => seq(
      field('unit', $.object_reference),
      choice(
        seq(
          $.keyword_from,
          $.term,
          optional(seq($.keyword_for, field('length', $._expression))),
        ),
        seq($.keyword_for, field('length', $._expression)),
      ),
    ),

    // TRIM([BOTH] ['x'] FROM y)
    // T-SQL: `CAST(a AS xml).value('.', 'int')`
    _method_call: $ => prec(1, seq(
      field('receiver', choice(
        $.subquery,
        $.parenthesized_expression,
        $.cast,
        $.invocation,
        alias($._method_call, $.invocation),
      )),
      $._dot,
      alias($._method_name, $.object_reference),
      $._open_paren,
      optional(comma_list($._argument, true)),
      $._close_paren,
    )),

    _method_name: $ => prec(1, field('name', $.identifier)),

    _trim_argument: $ => seq(
      choice(
        seq(
          choice($.keyword_both, $.keyword_leading, $.keyword_trailing),
          optional($._expression),
        ),
        $.literal,
        $.invocation,
      ),
      $.keyword_from,
      $.term,
      optional(seq($.keyword_for, field('length', $._expression))),
    ),

    invocation: $ => prec(1, seq(
      $.object_reference,
      $._open_paren,
      optional(choice(comma_list($._argument, true), $._unit_argument, $._trim_argument)),
      $._close_paren,
      optional($._aggregate_suffix),
    )),

    _search_modifier: $ => choice(
      seq($.keyword_in, $.keyword_boolean, $.keyword_mode),
      seq($.keyword_in, $.keyword_natural, $.keyword_language, $.keyword_mode, optional($._query_expansion)),
      $._query_expansion,
    ),

    _query_expansion: $ => seq($.keyword_with, $.keyword_query, $.keyword_expansion),

    _aggregate_suffix: $ => choice(
      seq($.within_group, optional($.filter_expression)),
      $.filter_expression,
      // MySQL: MATCH (a) AGAINST ('x' IN BOOLEAN MODE)
      seq($.keyword_against, wrapped_in_parenthesis(seq(
        choice($.literal, $.parameter, alias($._qualified_field, $.field)),
        optional($._search_modifier),
      ))),
    ),

    within_group: $ => seq(
      $.keyword_within,
      $.keyword_group,
      wrapped_in_parenthesis($.order_by),
    ),

    exists: $ => seq(
      $.keyword_exists,
      choice($.subquery, alias($._values_subquery, $.subquery)),
    ),

    partition_by: $ => seq(
        $.keyword_partition,
        $.keyword_by,
        comma_list($._expression, true),
    ),

    frame_definition: $ => seq(
        choice(
          seq(
            $.keyword_unbounded,
            $.keyword_preceding,
          ),
          seq(
              field("start",
                choice(
                  $.identifier,
                  $.binary_expression,
                  alias($._literal_string, $.literal),
                  alias($._integer, $.literal)
                )
              ),
              $.keyword_preceding,
          ),
          $._current_row,
          seq(
              field("end",
                choice(
                  $.identifier,
                  $.binary_expression,
                  alias($._literal_string, $.literal),
                  alias($._integer, $.literal)
                )
              ),
              $.keyword_following,
          ),
          seq(
            $.keyword_unbounded,
            $.keyword_following,
          ),
        ),
    ),

    window_frame: $ => seq(
        choice(
            $.keyword_range,
            $.keyword_rows,
            $.keyword_groups,
        ),

        choice(
            seq(
                $.keyword_between,
                $.frame_definition,
                optional(
                  seq(
                    $.keyword_and,
                    $.frame_definition,
                  )
                )
            ),
            seq(
                $.frame_definition,
            )
        ),
        optional(
            choice(
                $._exclude_current_row,
                $._exclude_group,
                $._exclude_ties,
                $._exclude_no_others,
            ),
        ),
    ),

    window_clause: $ => seq(
        $.keyword_window,
        $.identifier,
        $.keyword_as,
        $.window_specification,
    ),

    window_specification: $ => wrapped_in_parenthesis(optional($._window_parts)),

    _window_parts: $ => choice(
      seq($.partition_by, optional($.order_by), optional($.window_frame)),
      seq($.order_by, optional($.window_frame)),
      $.window_frame,
    ),

    window_function: $ => seq(
        $.invocation,
        optional(seq(choice($.keyword_ignore, $.keyword_respect), $.keyword_nulls)),
        $.keyword_over,
        choice(
            $.identifier,
            $.window_specification,
        ),
    ),

    _alias: $ => seq(
      optional($.keyword_as),
      field('alias', choice(
        $.identifier,
        alias($.keyword_at, $.identifier),
        alias($.keyword_operator, $.identifier),
        alias($._clause_word_alias, $.identifier),
      )),
    ),

    from: $ => prec.right(seq(
      $.keyword_from,
      optional(
        $.keyword_only,
      ),
      $._from_item,
      repeat(
        choice(
          seq(',', $._from_item),
          $.pivot_clause,
          $.apply_join,
          $.join,
          $.cross_join,
          $.lateral_join,
          $.lateral_cross_join,
        ),
      ),
      optional(alias($._unconditional_join, $.join)),
      optional($.where),
      optional($._from_grouping),
    )),

    _from_item: $ => seq(
      optional($.keyword_lateral),
      $.relation,
      optional($._relation_hint),
    ),

    _relation_hint: $ => choice($.table_hint, $.index_hint, alias($._sqlite_index_hint, $.index_hint)),

    _from_grouping: $ => prec.right(choice(
      seq(
        $.group_by,
        optional($.having),
        optional($.window_clause),
        optional($._from_ordering),
      ),
      seq($.having, optional($.window_clause), optional($._from_ordering)),
      seq($.window_clause, optional($._from_ordering)),
      seq($.qualify, optional($._from_ordering)),
      $._from_ordering,
    )),

    _from_ordering: $ => prec.right(choice(
      seq($.order_by, optional($._row_limit), optional($.for_clause)),
      seq($._row_limit, optional($.for_clause)),
      $.for_clause,
    )),

    _row_limit: $ => choice($.limit, $.offset_fetch),

    // T-SQL accepts these hints without `WITH`.
    _bare_table_hint: $ => paren_list(alias($._bare_hint_word, $.tsql_option_name), true),

    _bare_hint_word: _ => make_keyword_choice(
      'nolock', 'holdlock', 'updlock', 'rowlock', 'paglock', 'tablock', 'tablockx', 'xlock',
      'readpast', 'readuncommitted', 'readcommitted', 'repeatableread', 'serializable', 'nowait',
    ),

    table_hint: $ => seq(
      $.keyword_with,
      paren_list(
        choice(
          $.tsql_option_name,
          // FORCESEEK (index_name (column))
          seq(
            $.tsql_option_name,
            $._open_paren,
            field('index_name', choice($.identifier, alias($._natural_number, $.literal))),
            optional(paren_list($.identifier, true)),
            $._close_paren,
          ),
          seq(
            $.keyword_index,
            choice(
              paren_list(field('index_name', $.identifier), true),
              seq('=', field('index_name', $.identifier)),
            ),
          ),
        ),
        true,
      ),
    ),

    apply_join: $ => prec.right(seq(
      choice($.keyword_cross, $.keyword_outer),
      $.keyword_apply,
      $.relation,
    )),

    pivot_clause: $ => prec.right(seq(
      choice($.keyword_pivot, $.keyword_unpivot),
      $._open_paren,
      field('value', $._expression),
      $.keyword_for,
      field('column', $.object_reference),
      $.keyword_in,
      paren_list(seq(choice($.identifier, $.literal), optional($._alias)), true),
      $._close_paren,
      optional($._alias),
    )),

    offset_fetch: $ => prec.right(choice(seq(
      $.keyword_offset,
      field('offset', $._expression),
      choice($.keyword_row, $.keyword_rows),
      optional(seq(
        $.keyword_fetch,
        choice($.keyword_first, $.keyword_next),
        field('count', $._expression),
        choice($.keyword_row, $.keyword_rows),
        choice($.keyword_only, seq($.keyword_with, $.keyword_ties)),
      )),
    ),
    // PostgreSQL
    seq(
      $.keyword_fetch,
      choice($.keyword_first, $.keyword_next),
      optional(field('count', $._expression)),
      choice($.keyword_row, $.keyword_rows),
      choice($.keyword_only, seq($.keyword_with, $.keyword_ties)),
    ))),

    for_clause: $ => choice(seq(
      $.keyword_for,
      choice(
        seq(
          choice($.keyword_json, $.keyword_xml),
          comma_list($._for_option, true),
        ),
        $._row_lock,
        // A read-only cursor
        seq($.keyword_read, $.keyword_only),
      ),
    ),
    // MySQL
    seq($.keyword_lock, $.keyword_in, $.keyword_share, $.keyword_mode)),

    // PostgreSQL and MySQL
    _row_lock: $ => prec.right(seq(
      choice(
        $.keyword_update,
        seq($.keyword_no, $.keyword_key, $.keyword_update),
        $.keyword_share,
        seq($.keyword_key, $.keyword_share),
      ),
      optional(seq($.keyword_of, comma_list($.object_reference, true))),
      optional(choice($.keyword_nowait, seq($.keyword_skip, $.keyword_locked))),
    )),

    _for_option: $ => prec.right(seq(
      $.tsql_option_name,
      optional(wrapped_in_parenthesis($.literal)),
    )),

    // PostgreSQL: json_to_recordset(x) AS t(id int, name text)
    typed_column_list: $ => paren_list(
      seq(field('name', $.identifier), field('type', $._type)),
      true,
    ),

    _joined_relations: $ => seq(
      $._from_item,
      repeat1(choice(seq(',', $._from_item), $.join, $.cross_join, $.lateral_join, $.lateral_cross_join, $.apply_join)),
    ),

    _named_source: $ => seq(
      $.object_reference,
      optional(alias($._bare_table_hint, $.table_hint)),
    ),

    // `FOR` can also start a clause of the query after the table.
    _temporal_source: $ => seq($.object_reference, $.temporal_clause),

    // T-SQL and MariaDB
    temporal_clause: $ => seq(
      $.keyword_for,
      $.keyword_system_time,
      choice(
        seq($.keyword_as, $.keyword_of, $._temporal_bound),
        seq($.keyword_from, $._temporal_bound, $.keyword_to, $._temporal_bound),
        seq($.keyword_between, $._temporal_bound, $.keyword_and, $._temporal_bound),
        seq($.keyword_contained, $.keyword_in, $._open_paren, $._temporal_bound, ',', $._temporal_bound, $._close_paren),
        $.keyword_all,
      ),
    ),

    _temporal_bound: $ => choice($.literal, $.invocation, alias($._qualified_field, $.field)),

    // TABLESAMPLE BERNOULLI (10) REPEATABLE (1), TABLESAMPLE (10 PERCENT)
    table_sample: $ => prec.right(seq(
      $.keyword_tablesample,
      optional(field('method', choice($.keyword_system, $.identifier))),
      $._open_paren,
      $._expression,
      optional(choice($.keyword_percent, $.keyword_rows)),
      $._close_paren,
      optional(seq($.keyword_repeatable, wrapped_in_parenthesis($._expression))),
    )),

    _rowset_invocation: $ => seq(
      $.invocation,
      optional(choice(
        $.openjson_columns,
        seq($.keyword_with, $.keyword_ordinality),
      )),
    ),

    relation: $ => prec.right(
      seq(
        choice(
          $.subquery,
          $._rowset_invocation,
          $._named_source,
          $._temporal_source,
          wrapped_in_parenthesis($.values),
          wrapped_in_parenthesis($._joined_relations),
        ),
        optional(
          seq(
            $._alias,
            optional(choice(
              alias($._column_list, $.list),
              $.typed_column_list,
              alias($._bare_table_hint, $.table_hint),
            )),
          ),
        ),
        optional($.table_sample),
      ),
    ),

    // T-SQL: OPENJSON(@json) WITH (id int '$.id')
    openjson_columns: $ => seq(
      $.keyword_with,
      paren_list($.openjson_column, true),
    ),

    openjson_column: $ => seq(
      field('name', $.identifier),
      field('type', $._type),
      optional(field('path', alias($._literal_string, $.literal))),
      optional(seq($.keyword_as, $.keyword_json)),
    ),

    values: $ => seq(
      $.keyword_values,
      $.list,
      optional(
          repeat(
          seq(
            ',',
            $.list,
          ),
        ),
      ),
    ),

    // SQLite
    _sqlite_index_hint: $ => choice(
      seq($.keyword_indexed, $.keyword_by, field('index_name', $.identifier)),
      seq($.keyword_not, $.keyword_indexed),
    ),

    index_hint: $ => seq(
      choice(
        $.keyword_force,
        $.keyword_use,
        $.keyword_ignore,
      ),
      choice($.keyword_index, $.keyword_key),
      optional(
        seq(
          $.keyword_for,
          choice(
            $.keyword_join,
            seq(choice($.keyword_order, $.keyword_group), $.keyword_by),
          ),
        ),
      ),
      paren_list(field('index_name', $.identifier)),
    ),

    // MySQL and SQLite: a join without ON
    _unconditional_join: $ => prec(-1, seq(
      optional($._join_direction),
      $.keyword_join,
      $.relation,
      optional($._relation_hint),
    )),

    join: $ => choice(
      seq(
        choice(
          seq(optional($._join_direction), $.keyword_join),
          seq($._join_direction, $._hinted_join),
        ),
        $.relation,
        optional($._relation_hint),
        optional($.join),
        choice(
          seq(
            $.keyword_on,
            field("predicate", $._expression),
          ),
          seq(
            $.keyword_using,
            alias($._column_list, $.list),
          )
        )
      ),
      seq(
        $.keyword_natural,
        optional($._join_direction),
        $.keyword_join,
        $.relation,
        optional(seq($.keyword_using, alias($._column_list, $.list))),
      ),
    ),

    _join_direction: $ => choice(
      $.keyword_inner,
      seq(
        choice($.keyword_left, $.keyword_right, $.keyword_full),
        optional($.keyword_outer),
      ),
    ),

    // T-SQL
    _hinted_join: $ => seq(
      choice($.keyword_hash, $.keyword_loop, $.keyword_merge, $.keyword_remote),
      $.keyword_join,
    ),

    cross_join: $ => prec.right(
      seq(
        $.keyword_cross,
        $.keyword_join,
        $.relation,
        optional($.table_hint),
      )
    ),

    _lateral_source: $ => prec.right(seq(
      choice($._rowset_invocation, $.subquery),
      optional(seq(
        $._alias,
        optional(choice(alias($._column_list, $.list), $.typed_column_list)),
      )),
    )),

    lateral_join: $ => seq(
      optional(
        choice(
          // lateral joins cannot be right!
          $.keyword_left,
          seq($.keyword_left, $.keyword_outer),
          $.keyword_inner,
        ),
      ),
      $.keyword_join,
      $.keyword_lateral,
      $._lateral_source,
      $.keyword_on,
      choice(
        $._expression,
        $.keyword_true,
        $.keyword_false,
      ),
    ),

    lateral_cross_join: $ => seq(
      $.keyword_cross,
      $.keyword_join,
      $.keyword_lateral,
      $._lateral_source,
    ),

    where: $ => seq(
      $.keyword_where,
      choice(
        field("predicate", $._expression),
        seq($.keyword_current, $.keyword_of, field('cursor', $.identifier)),
      ),
    ),

    group_by: $ => seq(
      prec.right(seq(
        $.keyword_group,
        $.keyword_by,
        comma_list(choice($._expression, $.grouping_sets), true),
      )),
      // MySQL and T-SQL
      optional(seq($.keyword_with, choice($.keyword_rollup, $.keyword_cube))),
    ),

    grouping_sets: $ => seq(
      $.keyword_grouping,
      $.keyword_sets,
      paren_list(choice($._expression, $.grouping_sets), true),
    ),

    having: $ => seq(
      $.keyword_having,
      $._expression,
    ),

    // Snowflake, BigQuery, Databricks, Teradata
    qualify: $ => seq($.keyword_qualify, $._expression),

    order_by: $ => prec.right(seq(
      $.keyword_order,
      $.keyword_by,
      comma_list($.order_target, true),
    )),

    order_target: $ => seq(
      $._expression,
      optional(
        seq(
          choice(
            $.direction,
            seq(
              $.keyword_using,
              choice('<', '>', '<=', '>='),
            ),
          ),
        ),
      ),
      optional($._null_order),
    ),

    _null_order: $ => seq(
      $.keyword_nulls,
      choice($.keyword_first, $.keyword_last),
    ),

    limit: $ => prec.right(seq(
      $.keyword_limit,
      choice($._expression, $.keyword_all),
      optional(choice(
        $.offset,
        // MySQL: LIMIT offset, count
        seq(',', $._expression),
      )),
    )),

    offset: $ => prec.right(seq(
      $.keyword_offset,
      $._expression,
    )),

    returning: $ => seq(
      $.keyword_returning,
      $.select_expression,
      optional(choice(
        seq(
          $.keyword_into,
          optional($.keyword_strict),
          comma_list(field('target', $.identifier), true),
        ),
        $._into_clause,
      )),
    ),

    next_value_expression: $ => prec.right(seq(
      $.keyword_next,
      $.keyword_value,
      $.keyword_for,
      $.object_reference,
      optional(seq($.keyword_over, $.window_specification)),
    )),

    _expression: $ => prec(1,
      choice(
        $.next_value_expression,
        $.literal,
        alias(
          $._qualified_field,
          $.field,
        ),
        $.parameter,
        $.list,
        $.case,
        $.window_function,
        $.subquery,
        $.cast,
        alias($.implicit_cast, $.cast),
        $.exists,
        $.invocation,
        alias($._method_call, $.invocation),
        alias($._values_subquery, $.subquery),
        $.binary_expression,
        $.subscript,
        $.unary_expression,
        $.array,
        $.interval,
        $.between_expression,
        $.parenthesized_expression,
        $.object_id,
        $.collate_expression,
        $.odbc_escape,
        $.field_access,
        $.at_time_zone_expression,
      )
    ),

    // {fn NOW()}, {d '2020-01-01'}
    odbc_escape: $ => seq('{', choice(seq($.keyword_fn, $.invocation), $.literal), '}'),

    // PostgreSQL: (f(x)).name
    field_access: $ => prec.dynamic(-1, seq(
      $.parenthesized_expression,
      repeat1(seq($._dot, field('name', $.identifier))),
    )),

    _collation: $ => prec.right(seq($.identifier, optional(seq('.', $.identifier)))),

    collate_expression: $ => prec.left('binary_is', seq(
      field('expression', $._expression),
      $.keyword_collate,
      field('collation', $._collation),
    )),

    at_time_zone_expression: $ => prec.left('binary_is', seq(
      field('expression', $._expression),
      $.keyword_at,
      $.keyword_time,
      $.keyword_zone,
      field('zone', $._expression),
    )),

    parenthesized_expression: $ => prec(2, choice(
      wrapped_in_parenthesis($._expression),
      wrapped_in_parenthesis(alias($._compound_variable_assignment, $.binary_expression)),
    )),

    _subscript_start: _ => token.immediate(prec(1, '[')),

    // `parts[i]` is a subscript. `sum(x)[Total]` has an alias.
    _field_subscript_start: _ => token.immediate(prec(3, '[')),

    _subscript_range: $ => choice(
      field('subscript', $._expression),
      seq(
        optional(field('lower', $._expression)),
        ':',
        optional(field('upper', $._expression)),
      ),
    ),

    subscript: $ => prec.left('binary_is',
      seq(
        choice(
          seq(field('expression', alias($._qualified_field, $.field)), $._field_subscript_start),
          seq(field('expression', $._expression), $._subscript_start),
        ),
        $._subscript_range,
        "]",
      ),
    ),

    // PostgreSQL: OPERATOR(pg_catalog.=)
    _qualified_operator: $ => prec(1, seq(
      $.keyword_operator,
      $._open_paren,
      optional(seq($.identifier, $._dot)),
      choice($.op_other, '+', '-', '*', '/', '%', '^', '=', '<', '<=', '!=', '>=', '>', '<>'),
      $._close_paren,
    )),

    op_other: $ => token(
      choice(
        '->',
        '->>',
        '#>',
        '#>>',
        '~',
        '!~',
        '~*',
        '!~*',
        '|',
        '&',
        '#',
        '<<',
        '>>',
        '<<=',
        '>>=',
        '##',
        '<->',
        '<=>',
        '@>',
        '<@',
        '&&',
        '&<',
        '&>',
        '|>>',
        '<<|',
        '&<|',
        '|&>',
        '<^',
        '^>',
        '?#',
        '?-',
        '?|',
        '?-|',
        '?||',
        '@@',
        '@@@',
        '@?',
        '#-',
        '?&',
        '?',
        '-|-',
        '||',
        '^@',
      ),
    ),

    binary_expression: $ => choice(
      ...[
        ['+', 'binary_plus'],
        ['-', 'binary_plus'],
        ['*', 'binary_times'],
        ['/', 'binary_times'],
        ['%', 'binary_times'],
        [$.keyword_modulo, 'binary_times'],
        ['^', 'binary_exp'],
        ['=', 'binary_relation'],
        ['<', 'binary_relation'],
        ['<=', 'binary_relation'],
        ['!=', 'binary_relation'],
        ['>=', 'binary_relation'],
        ['>', 'binary_relation'],
        ['<>', 'binary_relation'],
        [$.op_other, 'binary_other'],
        [$._qualified_operator, 'binary_other'],
        [$._hash_operator, 'binary_other'],
        [$.keyword_is, 'binary_is'],
        [$.is_not, 'binary_is'],
        [$.similar_to, 'pattern_matching'],
        [$.not_similar_to, 'pattern_matching'],
        // binary_is precedence disambiguates `(is not distinct from)` from an
        // `is (not distinct from)` with a unary `not`
        [$.distinct_from, 'binary_is'],
        [$.not_distinct_from, 'binary_is'],
      ].map(([operator, precedence]) =>
        prec.left(precedence, seq(
          field('left', $._expression),
          field('operator', operator),
          field('right', $._expression)
        ))
      ),
      ...[$.keyword_like, $.not_like, $.keyword_regexp, $.keyword_match].map(operator =>
        prec.left('pattern_matching', seq(
          field('left', $._expression),
          field('operator', operator),
          field('right', $._expression),
          optional(seq($.keyword_escape, field('escape', $.literal))),
        ))
      ),
      ...[
        [$.keyword_and, 'clause_connective'],
        [$.keyword_or, 'clause_disjunctive'],
      ].map(([operator, precedence]) =>
        prec.left(precedence, seq(
          field('left', $._expression),
          field('operator', operator),
          field('right', $._expression)
        ))
      ),
      ...[
        [$.keyword_in, 'binary_in'],
        [$.not_in, 'binary_in'],
      ].map(([operator, precedence]) =>
        prec.left(precedence, seq(
          field('left', $._expression),
          field('operator', operator),
          field('right', choice($.list, $.subquery, alias($._values_subquery, $.subquery), alias($._qualified_field, $.field)))
        ))
      ),
    ),

    op_unary_other: $ => token(
      choice(
        '|/',
        '||/',
        '@',
        '~',
        '@-@',
        '@@',
        '#',
        '?-',
        '?|',
        '!!',
      ),
    ),

    unary_expression: $ => choice(
      ...[
        [$.keyword_not, 'unary_not'],
        [$.bang, 'unary_not'],
        [$.keyword_any, 'unary_not'],
        [$.keyword_some, 'unary_not'],
        [$.keyword_all, 'unary_not'],
        [$.op_unary_other, 'unary_other'],
        ['-', 'unary_sign'],
        ['+', 'unary_sign'],
      ].map(([operator, precedence]) =>
        prec.left(precedence, seq(
          field('operator', operator),
          field('operand', $._expression)
        ))
      ),
      // PostgreSQL and SQLite: a ISNULL
      prec.left('binary_is', seq(
        field('operand', $._expression),
        field('operator', $.keyword_isnull),
      )),
    ),

    between_expression: $ => choice(
      ...[
            [$.keyword_between, 'between'],
            [seq($.keyword_between, $._symmetry), 'between'],
            [seq($.keyword_not, $.keyword_between), 'between'],
        ].map(([operator, precedence]) =>
                prec.left(precedence, seq(
                field('left', $._expression),
                field('operator', operator),
                field('low', $._expression),
                $.keyword_and,
                field('high', $._expression)
            ))
        ),
    ),

    not_in: $ => seq(
      $.keyword_not,
      $.keyword_in,
    ),

    _values_query: $ => seq($.values, optional($._from_ordering)),

    _values_subquery: $ => wrapped_in_parenthesis($._values_query),

    subquery: $ => wrapped_in_parenthesis(
      $._dml_read
    ),

    list: $ => paren_list(choice($._expression, $._row_fields)),

    // PostgreSQL: (NEW.*)
    _row_fields: $ => seq($.object_reference, $._dot, '*'),

    literal: $ => prec(2,
      choice(
        $._integer,
        $._decimal_number,
        $._money,
        $._literal_string,
        $._bit_string,
        $._string_casting,
        $.keyword_true,
        $.keyword_false,
        $.keyword_null,
      ),
    ),
    _double_quote_string: _ => /"[^"]*"/,
    _backtick_quoted_string: _ => /`[^`]*`/,
    // The norm specify that between two consecutive string must be a return,
    // but this is good enough.
    _single_quote_string: _ => seq(/([uU]&|[nN])?'([^']|'')*'/, repeat(/'([^']|'')*'/)),

    _postgres_escape_string: _ => /(e|E)'([^']|\\')*'/,

    _literal_string: $ => prec(
      1,
      choice(
        $._single_quote_string,
        $._backslash_string,
        $._double_quote_string,
        $._dollar_quoted_string,
        $._postgres_escape_string,
      ),
    ),
    _natural_number: _ => /\d+/,
    _integer: $ => choice(
      prec(1, seq(choice("-", "+"), $._integer_digits)),
      $._integer_digits,
    ),

    _integer_digits: _ => /(0[xX][0-9A-Fa-f]+(_[0-9A-Fa-f]+)*)|(0[oO][0-7]+(_[0-7]+)*)|(0[bB][01]+(_[01]+)*)|(\d+(_\d+)*(e[+-]?\d+(_\d+)*)?)/,
    _decimal_number: $ => choice(
      prec(1, seq(choice("-", "+"), $._decimal_number_digits)),
      $._decimal_number_digits,
    ),

    // T-SQL: $5.00
    _money: _ => /\$\d+\.\d+/,
    _decimal_number_digits: _ => /((\d+(_\d+)*)?[.]\d+(_\d+)*(e[+-]?\d+(_\d+)*)?)|(\d+(_\d+)*[.](e[+-]?\d+(_\d+)*)?)/,
    _bit_string: $ => seq(/[bBxX]'([^']|'')*'/, repeat(/'([^']|'')*'/)),
    // The identifier should be followed by a string (no parenthesis allowed)
    _string_casting: $ => seq($.identifier, $._single_quote_string),

    bang: _ => '!',

    identifier: $ => choice(
      $._identifier,
      $._double_quote_string,
      $._backtick_quoted_string,
      $._bracket_quoted_identifier,
      $._tsql_parameter,
      $._temporary_table_name,
      $._sqlcmd_variable,
      seq("`", $._identifier, "`"),
    ),
    _bracket_quoted_identifier: _ => choice(
      token(prec(2, seq('[', /[^\]\[\s\d'"$:(+\-](?:[^\]]|\]\])*/, ']'))),
      // A subscript such as `a[1]` touches its array. A name does not.
      token(seq('[', /(?:[^\]\n]|\]\])+/, ']')),
    ),
    _tsql_parameter: $ => seq('@', $._identifier),
    // sqlcmd: $(DatabaseName)
    // sqlcmd: `$(Name)`, also inside a name such as `Orders_$(Env)`
    _sqlcmd_variable: _ => token(choice(
      /[A-Za-z_]?[A-Za-z0-9_]*(\$\([A-Za-z_][A-Za-z0-9_]*\)[A-Za-z0-9_]*)+/,
      // T-SQL: `$PARTITION.name(a)`
      /\$[pP][aA][rR][tT][iI][tT][iI][oO][nN]/,
    )),
    _temporary_table_name: _ => token(/##?[\p{L}_][\p{L}\p{M}\p{N}_]*/),
    tsql_compound_assignment_operator: _ => token(
      choice('+=', '-=', '*=', '/=', '%=', '&=', '^=', '|=', ':=', '=>'),
    ),
    // support nordic chars and umlaue
    _identifier: _ => /[\p{L}_][\p{L}\p{M}\p{N}_]*/,
  }

});

function number_type($, type, suffix) {
  return prec.right(1, seq(optional($.keyword_unsigned), type, optional(suffix)));
}

function optional_parenthesis(node) {
  return prec.right(
    choice(
      node,
      wrapped_in_parenthesis(node),
    ),
  )
}

function wrapped_in_parenthesis(node) {
  if (node) {
    return seq(sym('_open_paren'), node, sym('_close_paren'));
  }
  return seq(sym('_open_paren'), sym('_close_paren'));
}


function comma_list(field, requireFirst) {
  let sequence = seq(field, repeat(seq(',', field)));

  if (requireFirst) {
    return sequence;
  }

  return optional(sequence);
}

function paren_list(field, requireFirst) {
  return wrapped_in_parenthesis(
    comma_list(field, requireFirst),
  )
}

function statement_list(...items) {
  return seq(choice(...items), repeat(choice(...items, ';')));
}

function make_keyword_choice(...words) {
  return new RegExp(words.map(word => make_keyword(word).source).join("|"));
}

function make_keyword(word) {
  let str = "";
  for (var i = 0; i < word.length; i++) {
    str = str + "[" + word.charAt(i).toLowerCase() + word.charAt(i).toUpperCase() + "]";
  }
  return new RegExp(str);
}
