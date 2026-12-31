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
            /// Every token, at the place of its number.
            const EVERY: &'static [Self] = &[$(Self::$variant,)+];

            /// Returns the SQL text of this token.
            #[inline]
            #[must_use]
            pub const fn as_str(&self) -> &'static str {
                match self {
                    $(Self::$variant => tokens!(@text $variant $($text)?),)+
                }
            }

            /// Returns the text with a space in front.
            #[inline]
            pub(crate) const fn as_spaced_str(self) -> &'static str {
                match self {
                    $(Self::$variant => tokens!(@spaced $variant $($text)?),)+
                }
            }
        }
    };
    (@text $variant:ident) => { stringify!($variant) };
    (@text $variant:ident $text:literal) => { $text };
    (@spaced $variant:ident) => { concat!(" ", stringify!($variant)) };
    (@spaced $variant:ident $text:literal) => { concat!(" ", $text) };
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

/// Where a chunk of SQL wants a space around it.
#[derive(Clone, Copy)]
pub(crate) struct Spacing {
    /// What kind of chunk this is to the one in front of it.
    kind: u8,
    /// The kinds of chunk that need a space after this one.
    before: u8,
}

impl Spacing {
    /// Closing and separating punctuation, which nothing puts a space before.
    const CLOSE: u8 = 0;
    const OPERATOR: u8 = 1;
    const PAREN: u8 = 1 << 1;
    const WORD: u8 = 1 << 2;
    const ANY: u8 = Self::OPERATOR | Self::PAREN | Self::WORD;

    /// What the first chunk follows.
    pub(crate) const START: Self = Self::new(Self::CLOSE, 0);
    /// Names, values and keywords.
    pub(crate) const TERM: Self = Self::new(Self::WORD, Self::ANY);

    const fn new(kind: u8, before: u8) -> Self {
        Self { kind, before }
    }

    /// The spacing of raw text, which may bring its own spaces and
    /// punctuation.
    pub(crate) fn of_raw(text: &str) -> Self {
        let kind = match text.as_bytes() {
            [b' ' | b'\n' | b',' | b')' | b']' | b';', ..] | [b':', b':', ..] => Self::CLOSE,
            _ => Self::WORD,
        };
        let before = match text.as_bytes().last() {
            Some(b' ' | b'\n' | b'(' | b'[') => 0,
            // A function name touches its `(`: MySQL reads a built-in function
            // with a space there as a stored function.
            Some(b'_' | b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z') => Self::OPERATOR | Self::WORD,
            Some(0x80..) if text.ends_with(char::is_alphanumeric) => Self::OPERATOR | Self::WORD,
            _ => Self::ANY,
        };
        Self::new(kind, before)
    }

    /// Whether a space goes between this chunk and `next`.
    #[inline]
    pub(crate) const fn needs_space_before(self, next: Self) -> bool {
        self.before & next.kind != 0
    }
}

impl Token {
    /// The spacing of every token.
    const SPACING: [Spacing; Self::EVERY.len()] = {
        let mut spacing = [Spacing::TERM; Self::EVERY.len()];
        let mut index = 0;
        while index < spacing.len() {
            spacing[index] = Self::EVERY[index].find_spacing();
            index += 1;
        }
        spacing
    };

    #[inline]
    pub(crate) const fn spacing(self) -> Spacing {
        const SPACING: &[Spacing; Token::EVERY.len()] = &Token::SPACING;
        SPACING[self as usize]
    }

    const fn find_spacing(self) -> Spacing {
        match self {
            Self::LPAREN => Spacing::new(Spacing::PAREN, 0),
            Self::DOT => Spacing::new(Spacing::CLOSE, 0),
            Self::RPAREN => Spacing::new(Spacing::CLOSE, Spacing::OPERATOR | Spacing::WORD),
            Self::COMMA => Spacing::new(Spacing::CLOSE, Spacing::ANY),
            Self::SEMI => Spacing::new(Spacing::CLOSE, Spacing::OPERATOR),
            _ if self.is_operator() => Spacing::new(Spacing::OPERATOR, Spacing::ANY),
            _ => Spacing::TERM,
        }
    }
}

impl core::fmt::Display for Token {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}
