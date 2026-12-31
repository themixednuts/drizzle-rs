/// Adds `execute`, `all` and `get` to an async driver's prepared statement.
///
/// `$query` starts a query on an executor, and `$finish` takes the rows of one
/// that was read to its end.
macro_rules! sqlite_async_prepared_impl {
    ($executor:path, $row:ty, $query:path, $finish:path) => {
        impl<Marker, DecodedRow, Grouped> PreparedStatement<'_, Marker, DecodedRow, Grouped> {
            /// Binds `params` and runs the statement, returning the number of rows it
            /// changed.
            ///
            /// # Errors
            ///
            /// Returns [`DrizzleError::ParameterError`] when `params` do not match the
            /// statement's placeholders (missing, duplicated, or extra),
            /// or the database error when the statement fails.
            ///
            /// [`DrizzleError::ParameterError`]: drizzle_core::error::DrizzleError::ParameterError
            pub async fn execute<'b, const N: usize>(
                &'b self,
                conn: &impl $executor,
                params: [drizzle_core::param::ParamBind<
                    'b,
                    drizzle_sqlite::values::SQLiteValue<'b>,
                >; N],
            ) -> drizzle_core::error::Result<u64> {
                let (sql_str, params) = self.bind(params)?;
                let mut driver_params = Vec::with_capacity(params.len());
                driver_params.extend(params.iter().map(Into::into));
                let context = || {
                    drizzle_core::error::QueryContext::new(
                        sql_str,
                        &params.iter().collect::<Vec<_>>(),
                    )
                };

                conn.exec(sql_str, driver_params).await.with_query(context)
            }

            /// Binds `params`, runs the query, and decodes every row into `T`.
            ///
            /// # Errors
            ///
            /// Returns [`DrizzleError::ParameterError`] when `params` do not match the
            /// statement's placeholders (missing, duplicated, or extra),
            /// the database error when the query fails, or a decode error when a row
            /// does not fit `T`.
            ///
            /// [`DrizzleError::ParameterError`]: drizzle_core::error::DrizzleError::ParameterError
            ///
            /// # Compile-time checks
            ///
            /// The same checks as the query builder's `all`.
            pub async fn all<'b, T, Proof, const N: usize>(
                &'b self,
                conn: &impl $executor,
                params: [drizzle_core::param::ParamBind<
                    'b,
                    drizzle_sqlite::values::SQLiteValue<'b>,
                >; N],
            ) -> drizzle_core::error::Result<Vec<T>>
            where
                for<'r> Marker:
                    drizzle_core::row::DecodeQuery<&'r $row, DecodedRow, T, Grouped, Proof>,
            {
                let (sql_str, params) = self.bind(params)?;
                let mut driver_params = Vec::with_capacity(params.len());
                driver_params.extend(params.iter().map(Into::into));
                let context = || {
                    drizzle_core::error::QueryContext::new(
                        sql_str,
                        &params.iter().collect::<Vec<_>>(),
                    )
                };

                let mut rows = $query(conn, sql_str, driver_params).await.with_query(context)?;

                let mut results = Vec::new();
                while let Some(row) = rows.next().await.with_query(context)? {
                    let converted = <Marker as drizzle_core::row::DecodeSelectedRef<
                        &$row,
                        T,
                    >>::decode(&row)?;
                    results.push(converted);
                }
                $finish(rows);

                Ok(results)
            }

            /// Binds `params`, runs the query, and decodes its first row into `T`.
            ///
            /// Returns `None` when no row matches.
            ///
            /// # Errors
            ///
            /// Returns [`DrizzleError::ParameterError`] when `params` do not match the
            /// statement's placeholders (missing, duplicated, or extra), the database error when
            /// the query fails, or a decode error when the row does not fit `T`.
            ///
            /// [`DrizzleError::ParameterError`]: drizzle_core::error::DrizzleError::ParameterError
            ///
            /// # Compile-time checks
            ///
            /// The same checks as the query builder's `get`.
            pub async fn get<'b, T, Proof, const N: usize>(
                &'b self,
                conn: &impl $executor,
                params: [drizzle_core::param::ParamBind<
                    'b,
                    drizzle_sqlite::values::SQLiteValue<'b>,
                >; N],
            ) -> drizzle_core::error::Result<Option<T>>
            where
                for<'r> Marker:
                    drizzle_core::row::DecodeQuery<&'r $row, DecodedRow, T, Grouped, Proof>,
            {
                let (sql_str, params) = self.bind(params)?;
                let mut driver_params = Vec::with_capacity(params.len());
                driver_params.extend(params.iter().map(Into::into));
                let context = || {
                    drizzle_core::error::QueryContext::new(
                        sql_str,
                        &params.iter().collect::<Vec<_>>(),
                    )
                };
                let mut rows = $query(conn, sql_str, driver_params).await.with_query(context)?;

                let decoded = if let Some(row) = rows.next().await.with_query(context)? {
                    <Marker as drizzle_core::row::DecodeSelectedRef<&$row, T>>::decode(&row).map(Some)
                } else {
                    Ok(None)
                };
                while rows.next().await.with_query(context)?.is_some() {}
                $finish(rows);
                decoded
            }
        }
    };
}

pub(crate) use sqlite_async_prepared_impl;
