//! Shared `ON CONFLICT` builder machinery.

use core::marker::PhantomData;

use crate::expr::Expr;
use crate::sql::{SQL, Token};
use crate::traits::{ConflictTarget, NamedConstraint, SQLParam, ToSQL};
use crate::types::BooleanLike;

/// Marks an [`OnConflictBuilder`] whose target is a list of columns:
/// `ON CONFLICT (col1, col2)`. It can take a `WHERE`.
#[derive(Debug, Clone, Copy, Default)]
pub struct ConflictColumns;

/// Marks an [`OnConflictBuilder`] whose target is a constraint:
/// `ON CONFLICT ON CONSTRAINT "name"`. SQL allows no `WHERE` after it.
#[derive(Debug, Clone, Copy, Default)]
pub struct ConflictConstraint;

/// Builds the dialect's insert builder after an `ON CONFLICT` clause.
pub trait OnConflictOutput<'a, V: SQLParam, Schema, Table> {
    /// Builder returned by `.do_nothing()`.
    type OnConflictSet;
    /// Builder returned by `.do_update(...)`.
    type DoUpdateSet;
    /// The table's update model.
    type Update: ToSQL<'a, V>;

    /// Wraps the SQL so far in [`Self::OnConflictSet`].
    fn on_conflict(sql: SQL<'a, V>) -> Self::OnConflictSet;
    /// Wraps the SQL so far in [`Self::DoUpdateSet`].
    fn do_update(sql: SQL<'a, V>) -> Self::DoUpdateSet;
}

/// Builder for the `ON CONFLICT` clause of an INSERT, returned by the
/// dialect's `.on_conflict(...)`.
///
/// Finish it with [`do_nothing`](Self::do_nothing) or
/// [`do_update`](Self::do_update).
#[derive(Debug, Clone)]
pub struct OnConflictBuilder<'a, V, Schema, Table, Output, Target = ConflictColumns>
where
    V: SQLParam,
{
    /// The INSERT, up to and with the conflict target.
    sql: SQL<'a, V>,
    /// The condition of the target's `WHERE`.
    target_where: Option<SQL<'a, V>>,
    types: PhantomData<(Schema, Table, Output, Target)>,
}

impl<'a, V, Schema, Table, Output> OnConflictBuilder<'a, V, Schema, Table, Output>
where
    V: SQLParam,
{
    /// Starts the conflict clause of the INSERT `sql` for `target`. Of a
    /// partial index, this adds the `WHERE` too.
    #[must_use]
    pub fn on_columns(sql: SQL<'a, V>, target: &impl ConflictTarget<Table>) -> Self {
        Self {
            sql: sql
                .append(SQL::from_iter([Token::ON, Token::CONFLICT, Token::LPAREN]))
                .append(SQL::raw(target.conflict_keys()))
                .push(Token::RPAREN),
            target_where: target.conflict_where_clause().map(SQL::raw),
            types: PhantomData,
        }
    }

    /// Adds a `WHERE` to the conflict target, to match a partial unique
    /// index.
    ///
    /// A typed partial-index target already supplies its declared predicate.
    /// Calling this replaces it, so the new predicate must still identify the
    /// same unique index.
    ///
    /// # Compile-time checks
    ///
    /// The condition must be boolean and may only read columns of the
    /// inserted table; reading another table fails with "is not in this
    /// query's FROM/JOIN scope".
    #[must_use]
    pub fn r#where<E, ScopeProof>(mut self, condition: E) -> Self
    where
        E: Expr<'a, V>,
        E::Sources: crate::scope::RowSources
            + crate::scope::SourcesIn<crate::Cons<Table, crate::Nil>, ScopeProof>,
        E::SQLType: BooleanLike,
    {
        self.target_where = Some(condition.into_expr_sql());
        self
    }
}

impl<'a, V, Schema, Table, Output>
    OnConflictBuilder<'a, V, Schema, Table, Output, ConflictConstraint>
where
    V: SQLParam,
{
    /// Starts the conflict clause of the INSERT `sql` for the constraint
    /// `target`.
    #[must_use]
    pub fn on_constraint(sql: SQL<'a, V>, target: &impl NamedConstraint<Table>) -> Self {
        let on = [Token::ON, Token::CONFLICT, Token::ON, Token::CONSTRAINT];
        Self {
            sql: sql
                .append(SQL::from_iter(on))
                .append(SQL::ident(target.constraint_name())),
            target_where: None,
            types: PhantomData,
        }
    }
}

impl<'a, V, Schema, Table, Output, Target> OnConflictBuilder<'a, V, Schema, Table, Output, Target>
where
    V: SQLParam,
    Output: OnConflictOutput<'a, V, Schema, Table>,
{
    fn into_target_sql(self) -> SQL<'a, V> {
        match self.target_where {
            Some(condition) => self.sql.push(Token::WHERE).append(condition),
            None => self.sql,
        }
    }

    /// Finishes the clause with `DO NOTHING`.
    #[must_use]
    pub fn do_nothing(self) -> Output::OnConflictSet {
        let sql = self.into_target_sql();
        Output::on_conflict(sql.push(Token::DO).push(Token::NOTHING))
    }

    /// Finishes the clause with `DO UPDATE SET <set>`, updating the
    /// existing row. `set` is the table's `Update*` model.
    pub fn do_update(self, set: Output::Update) -> Output::DoUpdateSet {
        let sql = self
            .into_target_sql()
            .push(Token::DO)
            .push(Token::UPDATE)
            .push(Token::SET);
        Output::do_update(sql.append(set.into_sql()))
    }
}
