//! `#[drizzle::test]`: one test body for every driver of a dialect.
//!
//! The body is written as synchronous code whose calls do not fail. For each
//! driver, [`BodyVisitor`] rewrites the calls that run a statement: it awaits
//! them if the driver is asynchronous, notes the statement for the report of a
//! failing test, and panics on an error. `result!(..)` leaves the `Result`.
//!
//! The generated code uses `crate::common::helpers` of drizzle's own test
//! suite: `setup_db` of the driver's module and the trail of statements.

use drizzle_types::Dialect;
use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::{ToTokens, format_ident, quote};
use syn::spanned::Spanned;
use syn::visit_mut::{self, VisitMut};
use syn::{
    Attribute, Block, Error, Expr, ExprClosure, ExprMethodCall, FnArg, GenericArgument, Ident,
    ItemFn, Pat, PatIdent, PathArguments, Result, Type, parse_quote,
};

pub fn attribute_impl(args: TokenStream, item: TokenStream) -> TokenStream {
    expand(args.into(), item.into())
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

fn expand(args: TokenStream2, item: TokenStream2) -> Result<TokenStream2> {
    let test = Test::parse(syn::parse2(item)?)?;
    let dialect = if args.is_empty() {
        dialect_of_directory(&test.name)?
    } else {
        let argument: Ident = syn::parse2(args)?;
        dialect_named(&argument.to_string()).ok_or_else(|| {
            Error::new(argument.span(), "expected `sqlite`, `postgres`, or `mysql`")
        })?
    };
    Ok(drivers(dialect)
        .iter()
        .map(|driver| test.expand(driver))
        .collect())
}

fn dialect_named(name: &str) -> Option<Dialect> {
    match name {
        "sqlite" => Some(Dialect::SQLite),
        "postgres" => Some(Dialect::PostgreSQL),
        "mysql" => Some(Dialect::MySQL),
        _ => None,
    }
}

/// The dialect whose directory the test's file is in.
fn dialect_of_directory(test: &Ident) -> Result<Dialect> {
    let file = proc_macro::Span::call_site().file();
    let mut dialects = file.split(['/', '\\']).filter_map(dialect_named);
    match (dialects.next(), dialects.next()) {
        (Some(dialect), None) => Ok(dialect),
        _ => Err(Error::new(
            test.span(),
            format!(
                "`{file}` is not in a `sqlite`, `postgres`, or `mysql` directory: name the dialect, as in `#[drizzle::test(sqlite)]`"
            ),
        )),
    }
}

// ===========================================================================
// Drivers
// ===========================================================================

struct Driver {
    feature: &'static str,
    is_async: bool,
    /// Whether the cursors of `rows()` are asynchronous.
    has_async_rows: bool,
    /// The method that gives the connection to a prepared statement.
    connection: &'static str,
}

fn drivers(dialect: Dialect) -> &'static [Driver] {
    const fn driver(
        feature: &'static str,
        is_async: bool,
        has_async_rows: bool,
        connection: &'static str,
    ) -> Driver {
        Driver {
            feature,
            is_async,
            has_async_rows,
            connection,
        }
    }
    match dialect {
        Dialect::SQLite => {
            const {
                &[
                    driver("rusqlite", false, false, "conn"),
                    driver("libsql", true, true, "conn"),
                    driver("turso", true, true, "conn"),
                ]
            }
        }
        Dialect::PostgreSQL => {
            const {
                &[
                    driver("postgres-sync", false, false, "conn_mut"),
                    driver("tokio-postgres", true, false, "conn"),
                ]
            }
        }
        Dialect::MySQL => {
            const {
                &[
                    driver("mysql-sync", false, false, "conn_mut"),
                    driver("mysql-async", true, false, "conn_mut"),
                ]
            }
        }
    }
}

impl Driver {
    /// The macros that a body can use.
    fn macros(&self) -> TokenStream2 {
        let connection = Ident::new(self.connection, Span::call_site());
        let calls = if self.is_async {
            quote! {
                macro_rules! result {
                    ($e:expr) => { $e.await };
                }
                // Without an `async move` block around the future, which
                // would take values that the test still uses.
                macro_rules! catch {
                    ($e:expr) => {
                        ::futures_util::future::FutureExt::catch_unwind(
                            ::std::panic::AssertUnwindSafe($e),
                        )
                        .await
                    };
                }
            }
        } else {
            quote! {
                macro_rules! result {
                    ($e:expr) => { $e };
                }
                macro_rules! catch {
                    ($e:expr) => {
                        ::std::panic::catch_unwind(::std::panic::AssertUnwindSafe(|| $e))
                    };
                }
            }
        };
        let rows = if self.has_async_rows {
            quote! {
                macro_rules! next_row {
                    ($rows:expr) => { $rows.next().await };
                }
                macro_rules! collect_rows {
                    ($rows:expr) => { $rows.collect::<::std::vec::Vec<_>>().await };
                }
            }
        } else {
            quote! {
                macro_rules! next_row {
                    ($rows:expr) => { $rows.next().transpose() };
                }
                macro_rules! collect_rows {
                    ($rows:expr) => {
                        $rows.collect::<drizzle::Result<::std::vec::Vec<_>>>()
                    };
                }
            }
        };
        quote! {
            #calls
            #rows
            macro_rules! drizzle_client {
                () => { db.#connection() };
            }
        }
    }
}

// ===========================================================================
// The test function
// ===========================================================================

struct Test {
    attributes: Vec<Attribute>,
    name: Ident,
    db: PatIdent,
    db_type: Type,
    schema: Type,
    body: Block,
}

impl Test {
    fn parse(function: ItemFn) -> Result<Self> {
        let signature = &function.sig;
        let modifier = (signature.asyncness.map(|token| token.span()))
            .or_else(|| signature.constness.map(|token| token.span()))
            .or_else(|| signature.unsafety.map(|token| token.span()))
            .or_else(|| (!signature.generics.params.is_empty()).then(|| signature.generics.span()));
        if let Some(span) = modifier {
            return Err(Error::new(
                span,
                "a `#[drizzle::test]` is a plain `fn` without generics; the calls of asynchronous drivers are awaited for it",
            ));
        }

        let parameter = signature.inputs.first();
        let usage = || {
            Error::new(
                signature.inputs.span(),
                "a `#[drizzle::test]` has one parameter, `db: &mut TestDb<Schema>`; `schema` is a variable of the body",
            )
        };
        let (Some(FnArg::Typed(parameter)), 1) = (parameter, signature.inputs.len()) else {
            return Err(usage());
        };
        let Pat::Ident(db) = &*parameter.pat else {
            return Err(usage());
        };
        if db.ident != "db" {
            return Err(usage());
        }
        Ok(Self {
            name: signature.ident.clone(),
            db: db.clone(),
            schema: type_argument(&parameter.ty).ok_or_else(usage)?.clone(),
            db_type: (*parameter.ty).clone(),
            attributes: function.attrs,
            body: *function.block,
        })
    }

    fn expand(&self, driver: &Driver) -> TokenStream2 {
        let Self {
            attributes,
            db,
            schema,
            ..
        } = self;
        let name = self.name.to_string();
        let feature = driver.feature;
        let driver_name = feature.replace('-', "_");
        let module = format_ident!("{}_{driver_name}", self.name);
        let setup = format_ident!("{driver_name}_setup");
        let (test, asyncness, wait) = if driver.is_async {
            (quote!(#[tokio::test]), quote!(async), quote!(.await))
        } else {
            (quote!(#[test]), quote!(), quote!())
        };
        let reference = match &self.db_type {
            Type::Reference(reference) => {
                let mutability = reference.mutability;
                quote!(& #mutability)
            }
            _ => TokenStream2::new(),
        };
        let macros = driver.macros();
        let mut body = self.body.clone();
        BodyVisitor {
            is_async: driver.is_async,
            in_result: false,
            in_closure: false,
        }
        .visit_block_mut(&mut body);

        quote! {
            #[cfg(feature = #feature)]
            mod #module {
                #[allow(unused_imports)]
                use super::*;

                #test
                #(#attributes)*
                #[allow(unused_macros, unused_mut, unused_variables)]
                #asyncness fn run() -> drizzle::Result<()> {
                    let (mut __db, schema) =
                        crate::common::helpers::#setup::setup_db::<#schema>() #wait;
                    let __trail = __db.trace(#name);
                    const DRIVER: &str = #feature;
                    let #db = #reference __db;
                    #macros
                    #body
                    ::core::result::Result::Ok(())
                }
            }
        }
    }
}

/// `Schema` of `TestDb<Schema>` or a reference to it.
fn type_argument(ty: &Type) -> Option<&Type> {
    let path = match ty {
        Type::Reference(reference) => return type_argument(&reference.elem),
        Type::Path(path) => &path.path,
        _ => return None,
    };
    let PathArguments::AngleBracketed(arguments) = &path.segments.last()?.arguments else {
        return None;
    };
    match (arguments.args.first(), arguments.args.len()) {
        (Some(GenericArgument::Type(schema)), 1) => Some(schema),
        _ => None,
    }
}

// ===========================================================================
// The body
// ===========================================================================

struct BodyVisitor {
    is_async: bool,
    /// Inside `result!` or `catch!`, whose own call keeps its `Result`. The
    /// closures of transactions are made asynchronous there too.
    in_result: bool,
    /// In a closure, whose `?` ends a transaction and not the test.
    in_closure: bool,
}

impl VisitMut for BodyVisitor {
    fn visit_expr_closure_mut(&mut self, closure: &mut ExprClosure) {
        let outer = std::mem::replace(&mut self.in_closure, true);
        visit_mut::visit_expr_closure_mut(self, closure);
        self.in_closure = outer;
    }

    fn visit_expr_mut(&mut self, expr: &mut Expr) {
        // An error that the test returns would have no line and no trail.
        if !self.in_closure
            && let Expr::Try(call) = expr
            && let Expr::Macro(inner) = &mut *call.expr
            && inner.mac.path.is_ident("result")
        {
            let source = inner.mac.tokens.to_string();
            self.visit_expr_mut(&mut call.expr);
            let result = &call.expr;
            *expr = parse_quote!({
                let __result = #result;
                __trail.check(#source, ::core::default::Default::default(), __result)
            });
            return;
        }

        if let Expr::Macro(call) = expr
            && (call.mac.path.is_ident("result") || call.mac.path.is_ident("catch"))
        {
            if let Ok(mut inner) = call.mac.parse_body::<Expr>() {
                let outer = std::mem::replace(&mut self.in_result, true);
                self.visit_expr_mut(&mut inner);
                self.in_result = outer;
                call.mac.tokens = inner.into_token_stream();
            }
            return;
        }

        visit_mut::visit_expr_mut(self, expr);

        let Expr::MethodCall(call) = expr else { return };
        let method = call.method.to_string();
        if self.is_async && matches!(method.as_str(), "transaction" | "savepoint") {
            for argument in &mut call.args {
                if let Expr::Closure(ExprClosure { asyncness, .. }) = argument {
                    // Not `move`: the closure is done when the call is, so it
                    // can borrow what the test uses afterwards.
                    asyncness.get_or_insert_default();
                }
            }
        }
        if self.in_result {
            return;
        }
        let statement = match (method.as_str(), call.args.len()) {
            ("transaction" | "savepoint", _)
            | ("migrate" | "push" | "find_many" | "find_first", 0) => StatementOf::None,
            ("execute" | "all" | "get", 0) => StatementOf::Receiver,
            ("execute" | "all" | "get", 1) if is_variable(&call.receiver) => StatementOf::Argument,
            ("execute" | "all" | "get" | "find_many" | "find_first", 2)
                if is_variable(&call.receiver) =>
            {
                StatementOf::Prepared
            }
            _ => return,
        };
        *expr = self.checked(call, &statement);
    }
}

/// Where a call has the statement that it runs.
enum StatementOf {
    /// `db.select(..).all()`
    Receiver,
    /// `db.all(statement)`
    Argument,
    /// `prepared.all(connection, parameters)`
    Prepared,
    /// `db.transaction(..)`, and the relational queries, which have several.
    None,
}

fn is_variable(receiver: &Expr) -> bool {
    matches!(receiver, Expr::Path(_))
}

impl BodyVisitor {
    /// The call, with a panic on an error and its statement in the trail.
    fn checked(&self, call: &ExprMethodCall, statement: &StatementOf) -> Expr {
        let wait = self.is_async.then(|| quote!(.await));
        let ExprMethodCall {
            receiver,
            method,
            args,
            ..
        } = call;
        let (before, statement, run) = match statement {
            StatementOf::Receiver => (
                quote!(let __statement = #receiver;),
                quote!(__trail.render(&__statement)),
                quote!(__statement.#method()),
            ),
            StatementOf::Argument => {
                let statement = &args[0];
                (
                    quote!(let __statement = #statement;),
                    quote!(__trail.render(&__statement)),
                    quote!(#receiver.#method(__statement)),
                )
            }
            StatementOf::Prepared => {
                let parameters = &args[1];
                (
                    quote!(),
                    quote!((#receiver.to_string(), stringify!(#parameters).to_owned())),
                    quote!(#call),
                )
            }
            StatementOf::None => (
                quote!(),
                quote!((::std::string::String::new(), ::std::string::String::new())),
                quote!(#call),
            ),
        };
        parse_quote!({
            #before
            let __rendered = #statement;
            let __result = #run #wait;
            __trail.check(stringify!(#call), __rendered, __result)
        })
    }
}
