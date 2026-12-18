//! Redaction before anything is written.

use super::*;

#[tokio::test]
async fn secrets_in_details_and_reasons_never_reach_the_database() {
    let e = env().await;
    // Built at run time so this file contains no secret-shaped literals.
    let api_key = format!("sk-ant-api03-{}AA", "aB3dE6gH9jK2".repeat(8));
    let github = format!("ghp_{}", "Zx9Yw8Vu7Ts6".repeat(3));
    let aws = format!("AKIA{}", "Q7ZP2M5X".repeat(2));
    let jwt = format!(
        "eyJhbGciOiJIUzI1NiJ9.eyJ{}.{}",
        "c3ViIjoiMTIzNDU2Nzg5MCJ9", "dBjftJeZ4CVPmB92K27uhbUJU1p1r"
    );
    let url_pw = "Tr0ub4dor-in-url";
    let plain_pw = "hunter2-plain-password";
    let random = "q7Rk2ZpL9vXw4NbT6yHc8MdF3sJg5AeU";
    let nested = "nested-token-value-777";
    let secrets = [
        api_key.as_str(),
        github.as_str(),
        aws.as_str(),
        jwt.as_str(),
        url_pw,
        plain_pw,
        random,
        nested,
        "pin-0451",
    ];

    let details = json!({
        "request": {
            "url": format!("https://svc:{url_pw}@api.example.com/v1/items?api_key={github}&page=2"),
            "headers": { "Authorization": format!("Bearer {jwt}"), "Content-Type": "application/json", "X-Api-Key": api_key },
        },
        "password": plain_pw,
        "pin": "pin-0451",
        "config": { "aws_access_key_id": aws, "region": "eu-west-1", "retries": 3, "max_tokens": 4096 },
        "note": format!("user pasted {api_key} into chat"),
        "opaque": random,
        "items": [{ "sessionToken": nested }, { "name": "ok" }],
        "log": format!("login failed for bob password={plain_pw} from 10.0.0.7"),
    });
    let rec = e
        .svc
        .audit()
        .record(
            AuditEntry::custom(
                ActorRef::employee(EmployeeId::new()),
                "tool.invoke",
                "tool",
                AuditOutcome::Failed,
            )
            .with_resource_id(format!("http.fetch?token={nested}"))
            .with_reason(format!(
                "upstream rejected key {api_key}; retry with Bearer {jwt}"
            ))
            .with_details(details),
        )
        .await
        .unwrap();

    let stored = dump_audit(&e).await;
    for s in secrets {
        assert!(
            !stored.contains(s),
            "secret {s:?} reached the audit table:\n{stored}"
        );
        assert!(!serde_json::to_string(&rec).unwrap().contains(s));
    }
    // And nowhere else in the database file either.
    let tables: Vec<(String,)> =
        sqlx::query_as("SELECT name FROM sqlite_master WHERE type = 'table'")
            .fetch_all(e.db.pool())
            .await
            .unwrap();
    for (t,) in tables {
        for r in sqlx::query(sqlx::AssertSqlSafe(format!("SELECT * FROM \"{t}\"")))
            .fetch_all(e.db.pool())
            .await
            .unwrap()
        {
            for i in 0..r.len() {
                if let Ok(Some(text)) = r.try_get::<Option<String>, _>(i) {
                    for s in secrets {
                        assert!(!text.contains(s), "secret {s:?} found in table {t}");
                    }
                }
            }
        }
    }
    // What is not secret survives, so the entry is still useful.
    let d = &rec.details;
    assert_eq!(d["config"]["region"], "eu-west-1");
    assert_eq!(d["config"]["retries"], 3);
    assert_eq!(d["config"]["max_tokens"], 4096);
    assert_eq!(d["request"]["headers"]["Content-Type"], "application/json");
    assert_eq!(d["items"][1]["name"], "ok");
    assert_eq!(d["password"], "[redacted]");
    assert!(
        d["request"]["url"]
            .as_str()
            .unwrap()
            .starts_with("https://svc:[redacted]@api.example.com/v1/items?api_key=[redacted]")
    );
    assert!(
        d["log"]
            .as_str()
            .unwrap()
            .contains("login failed for bob password=[redacted] from 10.0.0.7")
    );
    assert!(
        rec.reason
            .as_deref()
            .unwrap()
            .starts_with("upstream rejected key [redacted]")
    );
    assert!(
        e.svc.audit().verify_chain().await.unwrap().ok,
        "the chain covers the redacted text"
    );

    // Oversized details are replaced by a note, not stored.
    let big = e
        .svc
        .audit()
        .record(entry(1).with_details(json!({ "blob": "lorem ipsum ".repeat(10_000) })))
        .await
        .unwrap();
    assert_eq!(
        big.details["omitted"],
        "details exceeded the audit size limit"
    );
}
