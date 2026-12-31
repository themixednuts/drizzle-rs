/// Declares [`Token`]. A variant renders as its own name unless it gives its
/// text.
macro_rules! tokens {
    ($(#[$meta:meta])* $($variant:ident $(= $text:literal)?,)+) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Token {
            $($variant,)+
        }

        impl Token {
            /// Returns the SQL text of this token.
            #[inline]
            #[must_use]
            pub const fn as_str(&self) -> &'static str {
                match self {
                    $(Self::$variant => tokens!(@text $variant $($text)?),)+
                }
            }
        }
    };
    (@text $variant:ident) => { stringify!($variant) };
    (@text $variant:ident $text:literal) => { $text };
}

tokens! {
    /// A SQL keyword, operator, or punctuation mark.
    ///
    /// Each variant renders as fixed text (see [`Token::as_str`]). Most render
    /// as their own name; operators and punctuation render as symbols, for
    /// example `EQ` as `=`, `LPAREN` as `(`, and `CONCAT` as `||`.
    ///
    /// # Examples
    ///
    /// ```
    /// use drizzle_core::Token;
    ///
    /// assert_eq!(Token::SELECT.as_str(), "SELECT");
    /// assert_eq!(Token::NE.as_str(), "<>");
    /// ```
    ABORT,
    ACTION,
    ADD,
    AFTER,
    ALL,
    ALTER,
    ALWAYS,
    ANALYZE,
    AND,
    ANY,
    AS,
    ASC,
    ATTACH,
    AUTOINCR = "AUTOINCREMENT",
    BEFORE,
    BEGIN,
    BETWEEN,
    BITAND = "&",
    BITNOT = "~",
    BITOR = "|",
    BLOB,
    BY,
    CASCADE,
    CASE,
    CAST,
    CHECK,
    COLLATE,
    COLUMN,
    COMMA = ",",
    COMMIT,
    CONCAT = "||",
    CONCURRENTLY,
    CONFLICT,
    CONSTRAINT,
    CREATE,
    CTIME,
    CURRENT,
    DATA,
    DATABASE,
    DEFAULT,
    DEFERRABLE,
    DEFERRED,
    DELETE,
    DESC,
    DETACH,
    DISTINCT,
    DO,
    DOT = ".",
    DROP,
    DUPLICATE,
    EACH,
    ELSE,
    END,
    EOF,
    EQ = "=",
    ESCAPE,
    EXCEPT,
    EXCLUDE,
    EXCLUDED,
    EXCLUSIVE,
    EXISTS,
    EXPLAIN,
    FAIL,
    FILTER,
    FIRST,
    FLOAT,
    FOLLOWING,
    FOR,
    FOREIGN,
    FROM,
    GE = ">=",
    GENERATED,
    GROUP,
    GROUPS,
    GT = ">",
    HAVING,
    ID,
    IF,
    IGNORE,
    ILLEGAL,
    IMMEDIATE,
    IN,
    INDEX,
    INDEXED,
    INITIALLY,
    INSERT,
    INSTEAD,
    INTEGER,
    INTERSECT,
    INTO,
    IS,
    ISNOT = "IS NOT",
    ISNULL,
    JOIN,
    KEY,
    LAST,
    LATERAL,
    LE = "<=",
    LIKE,
    LIMIT,
    LOCKED,
    LPAREN = "(",
    LSHIFT = "<<",
    LT = "<",
    MATCH,
    MATERIALIZED,
    MINUS = "-",
    NE = "<>",
    NO,
    NOT,
    NOTHING,
    NOTNULL,
    NOWAIT,
    NULL,
    NULLS,
    OF,
    OFFSET,
    ON,
    OR,
    ORDER,
    OTHERS,
    OVER,
    PARTITION,
    PLAN,
    PLUS = "+",
    PRAGMA,
    PRECEDING,
    PRIMARY,
    PTR,
    QUERY,
    RAISE,
    RANGE,
    RECURSIVE,
    REFERENCES,
    REFRESH,
    REINDEX,
    RELEASE,
    REM = "%",
    RENAME,
    REPLACE,
    RESTRICT,
    RETURNING,
    ROLLBACK,
    ROW,
    ROWS,
    RPAREN = ")",
    RSHIFT = ">>",
    SAVEPOINT,
    SELECT,
    SEMI = ";",
    SET,
    SHARE,
    SKIP,
    SLASH = "/",
    STAR = "*",
    STRING,
    TABLE,
    TEMP,
    THEN,
    TIES,
    TO,
    TRANSACTION,
    TRIGGER,
    UNBOUNDED,
    UNION,
    UNIQUE,
    UPDATE,
    USING,
    VACUUM,
    VALUES,
    VARIABLE,
    VIEW,
    VIRTUAL,
    WHEN,
    WHERE,
    WINDOW,
    WITH,
    WITHOUT,
}

impl Token {
    /// Returns `true` for operators, which are rendered with a space on each
    /// side (`=`, `+`, `||`, ...).
    #[inline]
    #[must_use]
    pub const fn is_operator(&self) -> bool {
        matches!(
            self,
            Self::EQ
                | Self::NE
                | Self::LT
                | Self::GT
                | Self::LE
                | Self::GE
                | Self::PLUS
                | Self::MINUS
                | Self::STAR
                | Self::SLASH
                | Self::REM
                | Self::CONCAT
                | Self::BITAND
                | Self::BITOR
                | Self::LSHIFT
                | Self::RSHIFT
        )
    }

    /// Returns `true` for punctuation (`(`, `)`, `,`, `;`, `.`), which is not
    /// spaced like a word.
    #[inline]
    #[must_use]
    pub const fn is_punctuation(&self) -> bool {
        matches!(
            self,
            Self::LPAREN | Self::RPAREN | Self::COMMA | Self::SEMI | Self::DOT
        )
    }
}

impl core::fmt::Display for Token {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}
