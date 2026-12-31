use drizzle::sqlite::prelude::*;

#[SQLiteTable]
pub struct Simple {
    #[column(PRIMARY)]
    pub id: i32,
    pub name: String,
}

#[derive(SQLiteSchema)]
pub struct SimpleSchema {
    pub simple: Simple,
}
