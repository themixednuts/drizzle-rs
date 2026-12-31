//! PostgreSQL enum tests

#[cfg(feature = "postgres")]
#[test]
fn enums_convert_to_and_from_names_and_numbers() {
    use crate::common::schema::postgres::Role;

    assert_eq!(Role::default(), Role::User);
    for (role, name, number) in [
        (Role::User, "User", 0),
        (Role::Admin, "Admin", 1),
        (Role::Moderator, "Moderator", 2),
    ] {
        assert_eq!(role.to_string(), name);
        assert_eq!(name.parse::<Role>().ok(), Some(role));
        assert_eq!(i64::from(role), number);
        assert_eq!(Role::try_from(number).ok(), Some(role));
    }
    assert!("Invalid".parse::<Role>().is_err());
}

#[cfg(feature = "aws-data-api")]
mod aws_data_api_traits {
    use crate::common::schema::postgres::Role;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default, drizzle::postgres::PostgresEnum)]
    #[repr(i64)]
    enum NumericRole {
        #[default]
        User = 0,
        Admin = 1,
    }

    fn assert_enum_row_traits<Row: ?Sized>()
    where
        Role: drizzle::core::FromDrizzleRow<Row> + drizzle::core::RowColumnList<Row>,
        Option<Role>: drizzle::core::FromDrizzleRow<Row> + drizzle::core::RowColumnList<Row>,
        NumericRole: drizzle::core::FromDrizzleRow<Row> + drizzle::core::RowColumnList<Row>,
        Option<NumericRole>: drizzle::core::FromDrizzleRow<Row> + drizzle::core::RowColumnList<Row>,
    {
    }

    #[test]
    fn postgres_enum_supports_aws_scalar_tuple_decoding() {
        assert_enum_row_traits::<drizzle::postgres::aws_data_api::Row>();
    }
}

// What the column stores; `crate::common::enums` covers reading and filtering.
#[cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]
mod storage {
    use drizzle::core::expr::*;
    use drizzle::postgres::prelude::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default, PostgresEnum)]
    #[repr(i64)]
    enum NumericRole {
        #[default]
        User = 0,
        Admin = 1,
        Moderator = 2,
    }

    // Integer storage, sized by the repr: `NumericRole` is `#[repr(i64)]`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PostgresEnum)]
    #[repr(i16)]
    enum SmallLevel {
        Low = -1,
        High = 300,
    }

    // Explicit discriminants without a repr: an `integer` column, as on SQLite.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PostgresEnum)]
    enum Rank {
        Bronze = 1,
        Gold = 3,
    }

    #[PostgresTable(name = "sized_enum_records")]
    struct SizedEnumRecord {
        #[column(primary)]
        id: i32,
        #[column(enum)]
        level: SmallLevel,
        #[column(enum)]
        rank: Rank,
        #[column(enum)]
        role: Option<NumericRole>,
    }

    #[derive(PostgresSchema)]
    struct SizedEnumSchema {
        records: SizedEnumRecord,
    }

    #[test]
    fn integer_enum_columns_are_sized_by_repr() {
        let ddl = SizedEnumRecord::ddl_sql();
        assert!(ddl.contains(r#""level" smallint NOT NULL"#), "{ddl}");
        assert!(ddl.contains(r#""rank" integer NOT NULL"#), "{ddl}");
        assert!(ddl.contains(r#""role" bigint"#), "{ddl}");
    }

    #[drizzle::test]
    fn sized_integer_enums_round_trip(db: &mut TestDb<SizedEnumSchema>) {
        let SizedEnumSchema { records } = schema;

        db.insert(records)
            .values([InsertSizedEnumRecord::new(1, SmallLevel::High, Rank::Gold)
                .with_role(NumericRole::Moderator)])
            .execute();
        db.insert(records)
            .values([InsertSizedEnumRecord::new(2, SmallLevel::Low, Rank::Bronze)])
            .execute();

        let rows: Vec<SelectSizedEnumRecord> = db
            .select(())
            .from(records)
            .r#where(eq(records.level, SmallLevel::High))
            .all();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].rank, Rank::Gold);
        assert_eq!(rows[0].role, Some(NumericRole::Moderator));

        let stored: Vec<(i16, i32)> = db
            .select((
                cast(records.level, drizzle::postgres::types::Int2),
                cast(records.rank, drizzle::postgres::types::Int4),
            ))
            .from(records)
            .order_by(records.id)
            .all();
        assert_eq!(stored, [(300, 3), (-1, 1)]);
    }

    // TEXT storage: the variant name in a text column, no CREATE TYPE, so
    // the schema does not list the enum.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PostgresEnum)]
    #[postgres_enum(text)]
    enum TextRole {
        Reader,
        Writer,
    }

    #[PostgresTable(name = "text_enum_records")]
    struct TextEnumRecord {
        #[column(primary)]
        id: i32,
        #[column(enum)]
        role: TextRole,
        #[column(enum)]
        optional_role: Option<TextRole>,
    }

    #[derive(PostgresSchema)]
    struct TextEnumSchema {
        records: TextEnumRecord,
    }

    #[test]
    fn text_enum_columns_are_text() {
        let ddl = TextEnumRecord::ddl_sql();
        assert!(ddl.contains(r#""role" text NOT NULL"#), "{ddl}");
        assert!(ddl.contains(r#""optional_role" text"#), "{ddl}");
    }

    #[drizzle::test]
    fn text_enum_round_trips(db: &mut TestDb<TextEnumSchema>) {
        let TextEnumSchema { records } = schema;

        db.insert(records)
            .values([
                InsertTextEnumRecord::new(1, TextRole::Writer).with_optional_role(TextRole::Reader)
            ])
            .execute();
        db.insert(records)
            .values([InsertTextEnumRecord::new(2, TextRole::Reader)])
            .execute();

        let writers: Vec<SelectTextEnumRecord> = db
            .select(())
            .from(records)
            .r#where(eq(records.role, TextRole::Writer))
            .all();
        assert_eq!(writers.len(), 1);
        assert_eq!(writers[0].id, 1);
        assert_eq!(writers[0].optional_role, Some(TextRole::Reader));

        db.update(records)
            .set(UpdateTextEnumRecord::default().with_role(TextRole::Writer))
            .r#where(eq(records.id, 2))
            .execute();
        let stored: Vec<(i32, String)> = db
            .select((
                records.id,
                cast(records.role, drizzle::postgres::types::Text),
            ))
            .from(records)
            .order_by(records.id)
            .all();
        assert_eq!(
            stored,
            [(1, "Writer".to_string()), (2, "Writer".to_string())]
        );

        let second: SelectTextEnumRecord = db
            .select(())
            .from(records)
            .r#where(eq(records.id, 2))
            .get()
            .expect("a row");
        assert_eq!(second.optional_role, None);
    }

    // A column default naming a variant is what the column stores: the
    // discriminant of an integer-stored enum, the label otherwise.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default, PostgresEnum)]
    enum DefaultLevel {
        #[default]
        Low = 1,
        High = 2,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default, PostgresEnum)]
    #[postgres_enum(text)]
    enum DefaultRole {
        #[default]
        Reader,
        Writer,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default, PostgresEnum)]
    enum DefaultMood {
        #[default]
        Calm,
        Busy,
    }

    #[PostgresTable(name = "enum_default_records")]
    struct EnumDefaultRecord {
        #[column(primary)]
        id: i32,
        #[column(enum, default = "High")]
        level: DefaultLevel,
        #[column(enum, default = DefaultLevel::High)]
        path_level: DefaultLevel,
        #[column(enum, default = 2)]
        number_level: DefaultLevel,
        #[column(enum, default = DefaultRole::Writer)]
        role: DefaultRole,
        #[column(enum, default = DefaultMood::Busy)]
        mood: DefaultMood,
    }

    #[derive(PostgresSchema)]
    struct EnumDefaultSchema {
        mood: DefaultMood,
        records: EnumDefaultRecord,
    }

    #[test]
    fn enum_defaults_are_what_the_column_stores() {
        let ddl = EnumDefaultRecord::ddl_sql();
        assert!(
            ddl.contains(r#""level" integer DEFAULT 2 NOT NULL"#),
            "{ddl}"
        );
        assert!(
            ddl.contains(r#""number_level" integer DEFAULT 2 NOT NULL"#),
            "{ddl}"
        );
        assert!(
            ddl.contains(r#""path_level" integer DEFAULT 2 NOT NULL"#),
            "{ddl}"
        );
        assert!(
            ddl.contains(r#""role" text DEFAULT 'Writer' NOT NULL"#),
            "{ddl}"
        );
        assert!(ddl.contains(r#"DEFAULT 'Busy' NOT NULL"#), "{ddl}");
    }

    #[drizzle::test]
    fn enum_defaults_apply(db: &mut TestDb<EnumDefaultSchema>) {
        let EnumDefaultSchema { records, .. } = schema;

        db.insert(records)
            .values([InsertEnumDefaultRecord::new(1)])
            .execute();

        let row: SelectEnumDefaultRecord = db
            .select(())
            .from(records)
            .r#where(eq(records.id, 1))
            .get()
            .expect("a row");
        assert_eq!(row.level, DefaultLevel::High);
        assert_eq!(row.path_level, DefaultLevel::High);
        assert_eq!(row.number_level, DefaultLevel::High);
        assert_eq!(row.role, DefaultRole::Writer);
        assert_eq!(row.mood, DefaultMood::Busy);
    }

    #[derive(PostgresEnum, Clone, Copy, Debug, Default, PartialEq)]
    enum Shift {
        #[default]
        Day,
        Night,
    }

    #[PostgresTable(name = "unmarked_enums")]
    struct Workers {
        #[column(primary)]
        id: i32,
        shift: Shift,
        other: Option<Shift>,
    }

    #[derive(PostgresSchema)]
    struct WorkerSchema {
        shift: Shift,
        workers: Workers,
    }

    /// The type of the field says that the column is an enum.
    #[drizzle::test]
    fn an_enum_column_needs_no_attribute(db: &mut TestDb<WorkerSchema>) {
        let WorkerSchema { workers, .. } = schema;
        assert!(Workers::ddl_sql().contains(r#""shift" "Shift" NOT NULL"#));
        db.insert(workers)
            .values([
                InsertWorkers::new(1, Shift::Night).with_other(Shift::Day),
                InsertWorkers::new(2, Shift::Day).with_other(Shift::Day),
            ])
            .execute();
        let rows: Vec<(i32, Shift)> = db
            .select((workers.id, workers.shift))
            .from(workers)
            .r#where((
                eq(workers.shift, Shift::Night),
                eq(coalesce(workers.other, Shift::Night), Shift::Day),
            ))
            .all();
        assert_eq!(rows, [(1, Shift::Night)]);
        #[cfg(feature = "query")]
        {
            let worker = result!(db.query(workers).find_first())?.expect("a worker");
            assert_eq!(
                (worker.shift, worker.other),
                (Shift::Night, Some(Shift::Day))
            );
        }
    }
}

#[cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]
mod several_native_enums {
    use crate::common::schema::postgres::*;

    #[drizzle::test]
    fn a_model_reads_each_native_enum(db: &mut TestDb<TaskSchema>) {
        let TaskSchema { task, .. } = schema;
        db.insert(task)
            .values([
                InsertTask::new("a", Priority::High, PostStatus::Published),
                InsertTask::new("b", Priority::Low, PostStatus::Archived),
            ])
            .execute();
        let rows: Vec<SelectTask> = db.select(()).from(task).order_by(task.id).all();
        let rows: Vec<_> = rows.iter().map(|row| (row.priority, row.status)).collect();
        assert_eq!(
            rows,
            [
                (Priority::High, PostStatus::Published),
                (Priority::Low, PostStatus::Archived),
            ]
        );
    }
}
