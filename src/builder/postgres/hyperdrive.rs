//! Cloudflare Hyperdrive connector (async, WASM-only).
//!
//! Hyperdrive is Cloudflare's connection pooler and query cache for PostgreSQL
//! databases. A Worker's Hyperdrive binding gives a `worker::Socket` that is
//! connected to the pooler and speaks the PostgreSQL wire protocol.
//!
//! This module only opens the connection. [`connect`] returns the
//! [`tokio`](crate::postgres::tokio) driver's handle, with everything that driver
//! has: transactions, prepared statements, relational queries, `migrate`, `push`
//! and `introspect`.
//!
//! # Requirements
//!
//! - `target_arch = "wasm32"`: the binding only links inside a Worker runtime.
//! - The `worker` crate.
//!
//! ```toml
//! [dependencies]
//! drizzle = { version = "0.6", features = ["hyperdrive", "uuid"] }
//! worker = "0.8"
//! ```
//!
//! ```toml
//! # wrangler.toml
//! [[hyperdrive]]
//! binding = "HYPERDRIVE"
//! id = "<your-hyperdrive-id>"
//! ```
//!
//! # TLS
//!
//! Hyperdrive ends TLS at the edge and the Worker reaches the pooler over a
//! private channel, so [`connect`] uses [`NoTls`](tokio_postgres::NoTls), as
//! Cloudflare documents.
//!
//! Connecting to a database without Hyperdrive, through
//! `worker::Socket::builder()`, does need TLS, which [`connect_raw`] does not
//! offer. Use the `worker` crate's `postgres_tls::PassthroughTls` (its
//! `tokio-postgres` feature) with `Config::connect_raw`, and pass the client to
//! [`Drizzle::new`](crate::postgres::tokio::Drizzle::new).
//!
//! # Quick start
//!
//! ```ignore
//! use drizzle::postgres::prelude::*;
//! use drizzle::postgres::hyperdrive;
//! use worker::{event, Context, Env, Request, Response};
//!
//! #[PostgresTable]
//! struct User {
//!     #[column(serial, primary)]
//!     id: i32,
//!     name: String,
//! }
//!
//! #[derive(PostgresSchema)]
//! struct AppSchema {
//!     user: User,
//! }
//!
//! #[event(fetch)]
//! async fn fetch(_req: Request, env: Env, _ctx: Context) -> worker::Result<Response> {
//!     let (db, AppSchema { user }) =
//!         hyperdrive::connect(&env.hyperdrive("HYPERDRIVE")?)
//!             .await
//!             .map_err(|e| worker::Error::RustError(e.to_string()))?;
//!
//!     db.insert(user)
//!         .values([InsertUser::new("Alice")])
//!         .execute()
//!         .await
//!         .map_err(|e| worker::Error::RustError(e.to_string()))?;
//!
//!     let users: Vec<SelectUser> = db
//!         .select(())
//!         .from(user)
//!         .all()
//!         .await
//!         .map_err(|e| worker::Error::RustError(e.to_string()))?;
//!
//!     Response::ok(format!("{} users", users.len()))
//! }
//! ```
//!
//! # Migrations
//!
//! Prefer to migrate from CI, or with `drizzle migrate` on the database's direct
//! connection string: many Worker invocations run at once, each only briefly.
//! When the Worker must migrate, call
//! [`Drizzle::migrate`](crate::postgres::tokio::Drizzle::migrate). Its advisory
//! lock makes concurrent invocations wait for each other, and
//! [`migrate_with_repair`](crate::postgres::tokio::Drizzle::migrate_with_repair)
//! finishes a migration that an evicted Worker left half done.
//!
//! ```ignore
//! use drizzle::migrations::Tracking;
//!
//! // Embeds the migration files at compile time (expands to a Vec).
//! let migrations = drizzle::include_migrations!("./migrations");
//!
//! // Inside a `worker::Result` function, convert drizzle errors before `?`.
//! let (mut db, _) = hyperdrive::connect::<AppSchema>(&env.hyperdrive("HYPERDRIVE")?)
//!     .await
//!     .map_err(|e| worker::Error::RustError(e.to_string()))?;
//! db.migrate(&migrations, Tracking::POSTGRES)
//!     .await
//!     .map_err(|e| worker::Error::RustError(e.to_string()))?;
//! ```
//!
//! `migrate` needs `&mut Drizzle` with no outstanding clones, so run it before
//! handing clones to other tasks.
//!
//! # Lifetime of the connection
//!
//! The task that drives the socket runs under
//! [`spawn_local`](worker::wasm_bindgen_futures::spawn_local) and ends with the
//! Worker invocation that started it. Connect in each invocation, and do not keep a
//! handle beyond the request: Hyperdrive's pooler makes connecting cheap.
//!
//! # Integer precision
//!
//! Unlike on D1 and Durable Objects, values do not pass through JavaScript numbers,
//! so `i64` and `numeric` are exact.

use drizzle_core::error::DrizzleError;
use tokio_postgres::{Config, NoTls};
use worker::{Hyperdrive, Socket};

use crate::builder::postgres::tokio_postgres::Drizzle;

/// `tokio_postgres::Error`'s `Display` is just "db error"; the server's actual
/// message lives in the `DbError` source. Its DETAIL line is left out: for a
/// constraint violation it holds the row's values.
fn describe(error: &tokio_postgres::Error) -> String {
    error.as_db_error().map_or_else(
        || error.to_string(),
        |db| format!("{} ({})", db.message(), db.code().code()),
    )
}

/// Connects to PostgreSQL through a Cloudflare Hyperdrive binding.
///
/// Returns the same `(Drizzle, Schema)` tuple as
/// [`Drizzle::new`](crate::postgres::tokio::Drizzle::new), for destructuring.
///
/// The connection string carried by the binding points at the local pooler
/// endpoint; TLS is terminated by Hyperdrive at the edge, so the wire to the
/// pooler is dialed with [`NoTls`].
///
/// # Errors
///
/// Returns [`DrizzleError::Other`] if the binding cannot open a socket, if its
/// connection string does not parse as a [`Config`], or if the PostgreSQL
/// startup handshake fails.
pub async fn connect<S: Default>(
    hyperdrive: &Hyperdrive,
) -> drizzle_core::error::Result<(Drizzle<S>, S)> {
    let socket = hyperdrive.connect().map_err(|e| {
        DrizzleError::Other(format!("hyperdrive: failed to open socket: {e}").into())
    })?;

    let config = hyperdrive
        .connection_string()
        .parse::<Config>()
        .map_err(|e| {
            DrizzleError::Other(format!("hyperdrive: invalid connection string: {e}").into())
        })?;

    connect_raw(&config, socket).await
}

/// Connects over an already-opened [`Socket`] using an explicit [`Config`].
///
/// Use this when the connection parameters need adjusting before the
/// handshake (`application_name`, `options`, a different `dbname`), or when
/// the socket does not come from a Hyperdrive binding. The handshake uses
/// [`NoTls`], so a direct socket only works against a server that accepts
/// unencrypted connections; see the module docs for TLS.
///
/// The connection driver future is spawned with
/// [`spawn_local`](worker::wasm_bindgen_futures::spawn_local); if it ever
/// resolves with an error, the error is written to the Worker console, since
/// there is no join handle to surface it through.
///
/// # Errors
///
/// Returns [`DrizzleError::Other`] if the PostgreSQL startup handshake fails.
pub async fn connect_raw<S: Default>(
    config: &Config,
    socket: Socket,
) -> drizzle_core::error::Result<(Drizzle<S>, S)> {
    let (client, connection) = config.connect_raw(socket, NoTls).await.map_err(|e| {
        DrizzleError::Other(format!("hyperdrive: connect failed: {}", describe(&e)).into())
    })?;

    // The connection future owns the socket and must be polled for the client
    // to make progress. It is not `Send`, so it cannot use `tokio::spawn`.
    worker::wasm_bindgen_futures::spawn_local(async move {
        if let Err(error) = connection.await {
            worker::console_error!(
                "hyperdrive: connection closed with error: {}",
                describe(&error)
            );
        }
    });

    Ok(Drizzle::new(client))
}
