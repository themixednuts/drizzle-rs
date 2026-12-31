use drizzle::postgres::prelude::*;

#[derive(PostgresEnum, Default, Copy, Clone, PartialEq, Debug)]
pub enum Role {
    #[default]
    User,
    Admin,
    Moderator,
}

#[derive(PostgresEnum, Default, Copy, Clone, PartialEq, Debug)]
pub enum PostStatus {
    #[default]
    Draft,
    Published,
    Archived,
}

#[derive(PostgresEnum, Default, Copy, Clone, PartialEq, Debug)]
pub enum Priority {
    Low,
    #[default]
    Medium,
    High,
}

#[PostgresTable]
pub struct Simple {
    #[column(serial, primary)]
    pub id: i32,
    pub name: String,
}

#[PostgresTable]
pub struct Task {
    #[column(serial, primary)]
    pub id: i32,
    pub title: String,
    #[column(enum)]
    pub priority: Priority,
    #[column(enum)]
    pub status: PostStatus,
}

#[derive(PostgresSchema)]
pub struct SimpleSchema {
    pub simple: Simple,
}

#[derive(PostgresSchema)]
pub struct TaskSchema {
    pub priority: Priority,
    pub status: PostStatus,
    pub task: Task,
}
