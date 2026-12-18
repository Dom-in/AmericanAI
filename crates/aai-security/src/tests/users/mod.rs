//! First run, users and roles, password checks, lockout, recovery, app lock.

mod login;
mod passwords;
mod roles;

use super::{OWNER_PW, env, pw, user_pw};
use crate::actor::{Actor, AuthStrength};
use crate::authz::Action;
use crate::error::SecurityError;
use crate::password::{NewCredential, PasswordParams};
use crate::roles::{CompanyScope, Role};
use crate::sessions::AuthMode;
use crate::users::{NewUser, UserStatus};
use crate::{AuditQuery, SecurityService};
use aai_core::id::{CompanyId, EmployeeId};
use chrono::Duration;
use sqlx::Row;
use std::sync::Arc;

/// Every text value of every `security_*` table, to prove what is NOT stored.
async fn dump_security_tables(pool: &sqlx::SqlitePool) -> String {
    let tables: Vec<(String,)> = sqlx::query_as(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'security_%'",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert!(
        tables.len() >= 6,
        "expected the security tables, found {tables:?}"
    );
    let mut out = String::new();
    for (t,) in tables {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!("SELECT * FROM {t}")))
            .fetch_all(pool)
            .await
            .unwrap();
        for r in rows {
            for i in 0..r.len() {
                if let Ok(Some(s)) = r.try_get::<Option<String>, _>(i) {
                    out.push_str(&s);
                    out.push('\n');
                }
            }
        }
    }
    out
}

/// Minimal join without pulling in a dependency: polls all futures to completion.
async fn futures_join<F: std::future::Future>(futs: Vec<F>) -> Vec<F::Output> {
    use std::pin::Pin;
    use std::task::Poll;
    let mut futs: Vec<Pin<Box<F>>> = futs.into_iter().map(Box::pin).collect();
    let mut out: Vec<Option<F::Output>> = futs.iter().map(|_| None).collect();
    std::future::poll_fn(|cx| {
        let mut pending = false;
        for (i, f) in futs.iter_mut().enumerate() {
            if out[i].is_none() {
                match f.as_mut().poll(cx) {
                    Poll::Ready(v) => out[i] = Some(v),
                    Poll::Pending => pending = true,
                }
            }
        }
        if pending {
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    })
    .await;
    out.into_iter().map(|o| o.expect("completed")).collect()
}
