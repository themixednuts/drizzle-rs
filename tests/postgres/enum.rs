//! PostgreSQL enum tests

// Unit tests for macro-generated enum behavior (no database needed)
#[cfg(feature = "postgres")]
mod unit_tests {
    use crate::common::schema::postgres::*;

    #[test]
    fn test_enum_from_str() {
        let user: Role = "User".parse().expect("Should parse User");
        let admin: Role = "Admin".parse().expect("Should parse Admin");
        let moderator: Role = "Moderator".parse().expect("Should parse Moderator");

        assert!(matches!(user, Role::User));
        assert!(matches!(admin, Role::Admin));
        assert!(matches!(moderator, Role::Moderator));
    }

    #[test]
    fn test_enum_from_str_error() {
        let result: Result<Role, _> = "Invalid".parse();
        assert!(result.is_err());
    }

    #[test]
    fn test_enum_display() {
        assert_eq!(Role::User.to_string(), "User");
        assert_eq!(Role::Admin.to_string(), "Admin");
        assert_eq!(Role::Moderator.to_string(), "Moderator");
    }

    #[test]
    fn test_enum_default() {
        let default = Role::default();
        assert!(matches!(default, Role::User));
    }

    #[test]
    fn test_enum_from_i64() {
        let user = Role::try_from(0i64).expect("Should convert 0 to User");
        let admin = Role::try_from(1i64).expect("Should convert 1 to Admin");
        let moderator = Role::try_from(2i64).expect("Should convert 2 to Moderator");

        assert!(matches!(user, Role::User));
        assert!(matches!(admin, Role::Admin));
        assert!(matches!(moderator, Role::Moderator));
    }

    #[test]
    fn test_enum_to_i64() {
        let user: i64 = Role::User.into();
        let admin: i64 = Role::Admin.into();
        let moderator: i64 = Role::Moderator.into();

        assert_eq!(user, 0);
        assert_eq!(admin, 1);
        assert_eq!(moderator, 2);
    }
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

// Database execution tests for enum storage/retrieval
#[cfg(all(
    feature = "uuid",
    any(feature = "postgres-sync", feature = "tokio-postgres")
))]
mod execution {
    use crate::common::schema::postgres::*;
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

    #[PostgresTable(name = "numeric_enum_records")]
    struct NumericEnumRecord {
        #[column(primary, serial)]
        id: i32,
        #[column(enum)]
        role: NumericRole,
        #[column(enum)]
        optional_role: Option<NumericRole>,
    }

    #[derive(PostgresSchema)]
    struct NumericEnumSchema {
        records: NumericEnumRecord,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default, PostgresEnum)]
    #[repr(i64)]
    enum UserRole {
        #[default]
        Member = 0,
        Admin = 1,
    }

    // `User.role: UserRole` used to generate a column type named `UserRole`,
    // the enum's own name. Column types live in the table's module now:
    // `user::Role`.
    #[PostgresTable(name = "collision_users")]
    struct User {
        #[column(primary, serial)]
        id: i32,
        #[column(enum)]
        role: UserRole,
    }

    #[derive(PostgresSchema)]
    struct UserSchema {
        user: User,
    }

    #[drizzle::test]
    fn column_type_does_not_take_the_name_of_its_enum(db: &mut TestDb<UserSchema>) {
        let UserSchema { user } = schema;

        // `with_role` spells `UserRole` beside the insert-state parameters.
        db.insert(user)
            .values([InsertUser::new(UserRole::Member).with_role(UserRole::Admin)])
            .execute();

        let rows: Vec<SelectUser> = db.select(()).from(user).all();
        assert_eq!(rows[0].role, UserRole::Admin);

        let column: user::Role = user.role;
        assert_eq!(column, User::role);
    }

    #[PostgresTable(name = "numeric_enum_parents")]
    struct NumericEnumParent {
        // Keep the repr enum first: optional relation decoding probes the
        // relation's first projected column for NULL.
        #[column(enum)]
        role: NumericRole,
        #[column(primary, serial)]
        id: i32,
    }

    #[PostgresTable(name = "numeric_enum_children")]
    struct NumericEnumChild {
        #[column(primary, serial)]
        id: i32,
        #[column(references = NumericEnumParent::id)]
        parent_id: Option<i32>,
    }

    #[derive(PostgresSchema)]
    struct NumericEnumRelationSchema {
        parents: NumericEnumParent,
        children: NumericEnumChild,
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

    #[allow(dead_code)]
    #[derive(Debug, PostgresFromRow)]
    struct PgComplexResult {
        id: uuid::Uuid,
        name: String,
        active: bool,
    }

    #[drizzle::test]
    fn enum_insert_and_select(db: &mut TestDb<ComplexSchema>) {
        let ComplexSchema { complex, .. } = schema;

        // Insert with different enum values
        let stmt = db.insert(complex).values([
            InsertComplex::new("Admin User", true, Role::Admin),
            InsertComplex::new("Regular User", true, Role::User),
            InsertComplex::new("Mod User", true, Role::Moderator),
        ]);
        stmt.execute();

        // Select and verify enum was stored correctly
        let stmt = db.select(()).from(complex).order_by([asc(complex.name)]);
        let results: Vec<PgComplexResult> = stmt.all();

        assert_eq!(results.len(), 3);
        assert_eq!(results[0].name, "Admin User");
        assert_eq!(results[1].name, "Mod User");
        assert_eq!(results[2].name, "Regular User");
    }

    #[drizzle::test]
    fn enum_filter_by_value(db: &mut TestDb<ComplexSchema>) {
        let ComplexSchema { complex, .. } = schema;

        let stmt = db.insert(complex).values([
            InsertComplex::new("Admin 1", true, Role::Admin),
            InsertComplex::new("Admin 2", true, Role::Admin),
            InsertComplex::new("User 1", true, Role::User),
        ]);
        stmt.execute();

        // Filter by enum value
        let stmt = db
            .select(())
            .from(complex)
            .r#where(eq(complex.role, Role::Admin));
        let results: Vec<PgComplexResult> = stmt.all();

        assert_eq!(results.len(), 2);
        assert!(results.iter().all(|r| r.name.starts_with("Admin")));
    }

    #[drizzle::test]
    fn enum_update(db: &mut TestDb<ComplexSchema>) {
        let ComplexSchema { complex, .. } = schema;

        let stmt = db
            .insert(complex)
            .values([InsertComplex::new("Test User", true, Role::User)]);
        stmt.execute();

        // Update enum value
        let stmt = db
            .update(complex)
            .set(UpdateComplex::default().with_role(Role::Admin))
            .r#where(eq(complex.name, "Test User"));
        stmt.execute();

        // Verify update by filtering
        let stmt = db
            .select(())
            .from(complex)
            .r#where(eq(complex.role, Role::Admin));
        let results: Vec<PgComplexResult> = stmt.all();

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].name, "Test User");
    }

    #[drizzle::test]
    fn enum_in_array_condition(db: &mut TestDb<ComplexSchema>) {
        let ComplexSchema { complex, .. } = schema;

        let stmt = db.insert(complex).values([
            InsertComplex::new("Admin", true, Role::Admin),
            InsertComplex::new("Moderator", true, Role::Moderator),
            InsertComplex::new("User", true, Role::User),
        ]);
        stmt.execute();

        let results: Vec<(String, Role)> = db
            .select((complex.name, complex.role))
            .from(complex)
            .r#where(in_array(complex.role, [Role::Admin, Role::Moderator]))
            .order_by([asc(complex.name)])
            .all();

        assert_eq!(
            results,
            vec![
                ("Admin".to_string(), Role::Admin),
                ("Moderator".to_string(), Role::Moderator),
            ]
        );
    }

    #[drizzle::test]
    fn integer_enum_filters_and_round_trips(db: &mut TestDb<NumericEnumSchema>) {
        let NumericEnumSchema { records } = schema;

        db.insert(records)
            .values([InsertNumericEnumRecord::new(NumericRole::User)])
            .execute();
        db.insert(records)
            .values([
                InsertNumericEnumRecord::new(NumericRole::Admin)
                    .with_optional_role(NumericRole::Admin),
                InsertNumericEnumRecord::new(NumericRole::Moderator)
                    .with_optional_role(NumericRole::Moderator),
            ])
            .execute();

        let rows: Vec<SelectNumericEnumRecord> = db
            .select(())
            .from(records)
            .order_by([asc(records.id)])
            .all();
        assert_eq!(rows[0].optional_role, None);
        assert_eq!(rows[1].optional_role, Some(NumericRole::Admin));
        assert_eq!(rows[2].optional_role, Some(NumericRole::Moderator));

        let roles: Vec<NumericRole> = db
            .select(records.role)
            .from(records)
            .r#where(in_array(
                records.role,
                [NumericRole::Admin, NumericRole::Moderator],
            ))
            .order_by([asc(records.id)])
            .all();

        assert_eq!(roles, vec![NumericRole::Admin, NumericRole::Moderator]);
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

        // Without a column, PostgreSQL has only the operands' types to go by.
        // An expression over an enum decodes as its label.
        let rows: Vec<(String, String)> = db
            .select((
                coalesce(Shift::Night, Shift::Day),
                case()
                    .when(eq(workers.id, 1), Shift::Night)
                    .r#else(Shift::Day),
            ))
            .from(workers)
            .order_by(workers.id)
            .all();
        let [night, day] = ["Night", "Day"].map(String::from);
        assert_eq!(rows, [(night.clone(), night.clone()), (night, day)]);
    }

    #[cfg(feature = "query")]
    #[drizzle::test]
    fn integer_enum_decodes_in_optional_relation(db: &mut TestDb<NumericEnumRelationSchema>) {
        let NumericEnumRelationSchema { parents, children } = schema;

        db.insert(parents)
            .values([InsertNumericEnumParent::new(NumericRole::Admin)])
            .execute();
        let parent: SelectNumericEnumParent = db.select(()).from(parents).get().expect("a row");

        db.insert(children)
            .values([InsertNumericEnumChild::new().with_parent_id(parent.id)])
            .execute();
        db.insert(children)
            .values([InsertNumericEnumChild::new()])
            .execute();

        let rows = db
            .query(children)
            .with(children.parent())
            .order_by(asc(children.id))
            .find_many();

        assert_eq!(
            rows[0].parent.as_ref().map(|row| row.role),
            Some(NumericRole::Admin)
        );
        assert!(rows[1].parent.is_none());
    }
}
