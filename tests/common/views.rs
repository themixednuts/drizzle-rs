/// Views: read like tables, defined by a builder, by raw SQL or by the
/// `query(..)` syntax.
macro_rules! shared_view_suite {
    ($dialect:ident, $table:ident, $schema:ident, $view:ident, $from_row:ident) => {
        mod shared_views {
            use super::*;
            use crate::common::helpers::sql_shape;
            use drizzle::core::expr::eq;
            use drizzle_core::tag;
            use drizzle::migrations::Schema as MigrationSchema;

            #[$table(NAME = "view_people")]
            struct Person {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                name: String,
                age: Option<i32>,
                active: bool,
            }

            #[$table(NAME = "view_notes")]
            struct Note {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                #[column(REFERENCES = Person::id)]
                author_id: i32,
                title: String,
            }

            #[derive($schema)]
            struct PeopleSchema {
                people: Person,
                notes: Note,
            }

            // The builder binds the WHERE value, but a view body cannot take
            // parameters: the DDL writes it as a literal.
            #[$view(
                                NAME = "its_people",
                                DEFINITION = {
                                    let PeopleSchema { people, .. } = PeopleSchema::new();
                                    drizzle::$dialect::builder::QueryBuilder::new::<PeopleSchema>()
                                        .select((people.id, people.name))
                                        .from(people)
                                        .r#where(eq(people.name, "It's"))
                                }
                            )]
            struct ItsPeople {
                id: i32,
                name: String,
            }

            #[$view(DEFINITION = "SELECT id FROM view_people")]
            struct DefaultNameView {
                id: i32,
            }

            #[$view(EXISTING, NAME = "view_kept_elsewhere")]
            struct ExistingView {
                id: i32,
            }

            #[derive($schema)]
            struct ViewSchema {
                people: Person,
                its_people: ItsPeople,
                default_name: DefaultNameView,
                existing: ExistingView,
            }

            #[derive($from_row, Debug, PartialEq)]
            #[from(ItsPeople)]
            struct ItsPerson {
                id: i32,
                name: String,
            }

            tag!(ViewTag, "v");

            #[drizzle::test($dialect)]
            fn views_are_created_and_read_like_tables(db: &mut TestDb<ViewSchema>) {
                let ViewSchema {
                    people,
                    its_people,
                    default_name,
                    ..
                } = schema;
                db.insert(people)
                    .values([
                        InsertPerson::new("It's", true).with_id(1),
                        InsertPerson::new("Other", true).with_id(2),
                    ])
                    .execute();

                let expected = ItsPerson {
                    id: 1,
                    name: "It's".to_string(),
                };
                let rows: Vec<ItsPerson> = db.select(ItsPerson::Select).from(its_people).all();
                assert_eq!(rows, [expected]);
                assert_eq!(DefaultNameView::VIEW_NAME, "default_name_view");
                let ids: Vec<i32> = db
                    .select(default_name.id)
                    .from(default_name)
                    .order_by(default_name.id)
                    .all();
                assert_eq!(ids, [1, 2]);

                let view = ItsPeople::alias::<ViewTag>();
                let query = db
                    .select((view.id, view.name))
                    .from(view)
                    .r#where(eq(view.name, "It's"));
                assert_eq!(
                    sql_shape(&query.to_sql().sql()),
                    "SELECTv.id,v.nameFROMits_peopleASvWHEREv.name=?"
                );
                let rows: Vec<(i32, String)> = query.all();
                assert_eq!(rows, [(1, "It's".to_string())]);
            }

            #[test]
            fn create_statements_write_literals_and_skip_existing_views() {
                let statements: Vec<_> = ViewSchema::new()
                    .create_statements()
                    .expect("create statements");
                let mut views: Vec<String> =
                    statements[1..].iter().map(|sql| sql_shape(sql)).collect();
                views.sort();
                assert_eq!(
                    views,
                    [
                        "CREATEVIEWdefault_name_viewASSELECTidFROMview_people;",
                        "CREATEVIEWits_peopleASSELECTview_people.id,view_people.name\
                         FROMview_peopleWHEREview_people.name='It''s';",
                    ]
                );
            }

            #[$view(
                NAME = "adults",
                query(
                    select(Person::id, Person::name),
                    from(Person),
                    filter(and(
                        eq(Person::active, true),
                        or(gt(Person::age, 17), is_null(Person::age))
                    )),
                    order_by(desc(Person::name)),
                    limit(2),
                    offset(1),
                )
            )]
            struct Adults {
                id: i32,
                name: String,
            }

            #[$view(
                NAME = "teens",
                query(
                    select(Person::name, Note::title),
                    from(Person),
                    join(Note, eq(Person::id, Note::author_id)),
                    filter(between(Person::age, 13, 19)),
                )
            )]
            struct Teens {
                name: String,
                title: String,
            }

            #[$view(
                NAME = "people_notes",
                query(
                    select(Person::name, Note::title),
                    from(Person),
                    left_join(Note, eq(Person::id, Note::author_id)),
                )
            )]
            struct PeopleNotes {
                name: String,
                title: Option<String>,
            }

            #[$view(
                NAME = "writers",
                query(
                    select(Person::name, count(Note::id)),
                    from(Person),
                    left_join(Note, eq(Person::id, Note::author_id)),
                    group_by(Person::name),
                    having(gt(count(Note::id), 0)),
                    order_by(asc(Person::name)),
                )
            )]
            struct Writers {
                name: String,
                notes: i64,
            }

            #[derive($schema)]
            struct QueryViewSchema {
                people: Person,
                notes: Note,
                adults: Adults,
                teens: Teens,
                people_notes: PeopleNotes,
                writers: Writers,
            }

            #[drizzle::test($dialect)]
            fn query_definitions_render_and_run(db: &mut TestDb<QueryViewSchema>) {
                // SQLite writes a boolean as a number.
                let shape = |sql: &str| sql_shape(sql).replace("=TRUE", "=1");
                assert_eq!(
                    shape(Adults::VIEW_DEFINITION_SQL),
                    "SELECTview_people.idASid,view_people.nameASnameFROMview_people\
                     WHERE(view_people.active=1\
                     AND(view_people.age>17ORview_people.ageISNULL))\
                     ORDERBYview_people.nameDESCLIMIT2OFFSET1"
                );
                assert_eq!(
                    shape(Teens::VIEW_DEFINITION_SQL),
                    "SELECTview_people.nameASname,view_notes.titleAStitleFROMview_people\
                     JOINview_notesONview_people.id=view_notes.author_id\
                     WHEREview_people.ageBETWEEN13AND19"
                );
                assert_eq!(
                    shape(PeopleNotes::VIEW_DEFINITION_SQL),
                    "SELECTview_people.nameASname,view_notes.titleAStitleFROMview_people\
                     LEFTJOINview_notesONview_people.id=view_notes.author_id"
                );
                assert_eq!(
                    shape(Writers::VIEW_DEFINITION_SQL),
                    "SELECTview_people.nameASname,COUNT(view_notes.id)ASnotesFROMview_people\
                     LEFTJOINview_notesONview_people.id=view_notes.author_id\
                     GROUPBYview_people.nameHAVINGCOUNT(view_notes.id)>0\
                     ORDERBYview_people.nameASC"
                );

                let QueryViewSchema {
                    people,
                    notes,
                    adults,
                    teens,
                    people_notes,
                    writers,
                } = schema;
                db.insert(people)
                    .values([
                        InsertPerson::new("Ada", true).with_id(1).with_age(40),
                        InsertPerson::new("Bob", true).with_id(2).with_age(15),
                        InsertPerson::new("Cy", false).with_id(3).with_age(50),
                        InsertPerson::new("Eve", true).with_id(5).with_age(18),
                    ])
                    .execute();
                db.insert(people)
                    .value(InsertPerson::new("Dan", true).with_id(4))
                    .execute();
                db.insert(notes)
                    .values([
                        InsertNote::new(1, "a").with_id(1),
                        InsertNote::new(1, "b").with_id(2),
                        InsertNote::new(2, "c").with_id(3),
                    ])
                    .execute();

                // Eve is the first and skipped.
                let rows: Vec<SelectAdults> = db.select(()).from(adults).order_by(adults.id).all();
                let rows: Vec<_> = rows.iter().map(|row| (row.id, row.name.as_str())).collect();
                assert_eq!(rows, [(1, "Ada"), (4, "Dan")]);

                let rows: Vec<(String, String)> =
                    db.select((teens.name, teens.title)).from(teens).all();
                assert_eq!(rows, [("Bob".to_string(), "c".to_string())]);

                let mut rows: Vec<(String, Option<String>)> = db
                    .select((people_notes.name, people_notes.title))
                    .from(people_notes)
                    .all();
                rows.sort();
                let rows: Vec<_> = rows
                    .iter()
                    .map(|(name, title)| (name.as_str(), title.as_deref()))
                    .collect();
                assert_eq!(
                    rows,
                    [
                        ("Ada", Some("a")),
                        ("Ada", Some("b")),
                        ("Bob", Some("c")),
                        ("Cy", None),
                        ("Dan", None),
                        ("Eve", None),
                    ]
                );

                let rows: Vec<(String, i64)> = db
                    .select((writers.name, writers.notes))
                    .from(writers)
                    .order_by(writers.name)
                    .all();
                assert_eq!(rows, [("Ada".to_string(), 2), ("Bob".to_string(), 1)]);
            }
        }
    };
}

pub(crate) use shared_view_suite;
