use super::*;
async fn rig() -> (tempfile::TempDir, App, Actor) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).await.unwrap();
    let a = App {
        store: Arc::new(store),
        uploads: Arc::new(tokio::sync::Semaphore::new(4)),
        max_events: 100,
        quota: 1024,
    };
    a.store.bootstrap("fixture").await.unwrap();
    let admin = a.auth("fixture", false, "qa").await.unwrap();
    q("INSERT INTO projects(id,name) VALUES('tide','QA')")
        .execute(a.db())
        .await
        .unwrap();
    let key = a
        .issue_key(
            &admin,
            "tide",
            &json!({"actor_id":"sender","role":"ingest"}),
        )
        .await
        .unwrap();
    let sender = a
        .auth(key["token"].as_str().unwrap(), false, "qa")
        .await
        .unwrap();
    (dir, a, sender)
}
#[tokio::test]
async fn every_sqlite_connection_uses_the_bounded_cache() {
    let (_dir, app, _) = rig().await;
    let pool = app.db();
    assert_eq!(pool.options().get_max_lifetime(), None);
    let mut connections = Vec::new();
    for _ in 0..pool.options().get_max_connections() {
        let mut connection = pool.acquire().await.unwrap();
        let size: i64 = sqlx::query_scalar("PRAGMA cache_size")
            .fetch_one(&mut *connection)
            .await
            .unwrap();
        assert_eq!(size, -512);
        connections.push(connection);
    }
}
fn sample(id: &str, t: i64) -> V {
    json!({"schema_version":1,"event_id":id,"kind":"error","severity":"error","environment":"qa","occurred_at":stamp(t),"exception":{"type":"Dummy"},"build_id":"next"})
}
#[tokio::test]
async fn lease_expiry_retry_and_quarantine() {
    let (_dir, app, s) = rig().await;
    let t = now();
    app.receive(&s, "tide", sample("a", t)).await.unwrap();
    q("UPDATE jobs SET lease='expired',until=?")
        .bind(t + 90)
        .execute(app.db())
        .await
        .unwrap();
    assert!(!app.work(t).await.unwrap());
    assert!(app.work(t + 91).await.unwrap());
    q("INSERT INTO jobs(project,id) VALUES('tide','a')")
        .execute(app.db())
        .await
        .unwrap();
    app.work(t + 92).await.unwrap();
    assert_eq!(
        scalar::<_, i64>("SELECT count FROM issues")
            .fetch_one(app.db())
            .await
            .unwrap(),
        1
    );
    app.receive(&s, "tide", sample("b", t)).await.unwrap();
    q("UPDATE events SET payload='malformed' WHERE id='b'")
        .execute(app.db())
        .await
        .unwrap();
    for n in [0, 5, 35] {
        assert!(app.work(t + n).await.unwrap());
    }
    assert_eq!(
        scalar::<_, String>("SELECT state FROM events WHERE id='b'")
            .fetch_one(app.db())
            .await
            .unwrap(),
        "quarantine"
    );
    app.db().close().await;
}
#[tokio::test]
async fn regression_only_from_trusted_lineage() {
    let (_dir, app, s) = rig().await;
    let t = now();
    let admin = app.auth("fixture", false, "qa").await.unwrap();
    app.receive(&s, "tide", sample("initial", t - 60))
        .await
        .unwrap();
    app.work(t).await.unwrap();
    let id: String = scalar("SELECT id FROM issues")
        .fetch_one(app.db())
        .await
        .unwrap();
    app.change(
        &admin,
        "tide",
        &id,
        1,
        &json!({"status":"Resolved","fix_build_id":"fixed"}),
    )
    .await
    .unwrap();
    q("INSERT INTO releases VALUES('tide','fixed',NULL),('tide','next','fixed')")
        .execute(app.db())
        .await
        .unwrap();
    for (event, time, trusted, want) in [
        ("late", t - 60, true, "Resolved"),
        ("untrusted", t + 50, false, "Resolved"),
        ("repeat", t + 60, true, "Regressed"),
    ] {
        app.receive(&s, "tide", sample(event, time)).await.unwrap();
        if trusted {
            q("UPDATE events SET trust='trusted' WHERE id=?")
                .bind(event)
                .execute(app.db())
                .await
                .unwrap();
        }
        app.work(t + 60).await.unwrap();
        assert_eq!(
            scalar::<_, String>("SELECT status FROM issues")
                .fetch_one(app.db())
                .await
                .unwrap(),
            want
        );
    }
    app.db().close().await;
}
#[tokio::test]
async fn retention_keeps_totals_and_receipts() {
    let (_dir, mut app, s) = rig().await;
    let t = now();
    let mut event = sample("a", t);
    event["attachments"] = json!([{"file_id":"f","kind":"minidump","size":1,"sha256":hash("a")}]);
    app.receive(&s, "tide", event.clone()).await.unwrap();
    app.work(t).await.unwrap();
    app.max_events = 1;
    assert_eq!(
        app.receive(&s, "tide", sample("b", t)).await.unwrap_err().0,
        429
    );
    let tmp = app.store.root.join("staging/test");
    std::fs::write(&tmp, "a").unwrap();
    app.quota = 0;
    assert_eq!(app.put("tide", "a", "f", &tmp).await.unwrap_err().0, 507);
    assert_eq!(
        scalar::<_, i64>("SELECT total FROM counters WHERE metric='rejected_project_quota'")
            .fetch_one(app.db())
            .await
            .unwrap(),
        1
    );
    app.quota = 1024;
    app.put("tide", "a", "f", &tmp).await.unwrap();
    app.work(t).await.unwrap();
    let later = t + 31 * 86400;
    assert_eq!(app.cleanup(later, true).await.unwrap()["bytes"], 1);
    assert_eq!(app.cleanup(later, false).await.unwrap()["files"], 1);
    assert_eq!(app.cleanup(later, false).await.unwrap()["files"], 0);
    assert_eq!(app.receive(&s, "tide", event).await.unwrap().0, 200);
    assert_eq!(
        scalar::<_, i64>("SELECT count FROM issues")
            .fetch_one(app.db())
            .await
            .unwrap(),
        1
    );
    app.db().close().await;
}
#[tokio::test]
async fn budget_and_cursor_scope() {
    let (_dir, app, s) = rig().await;
    let t = now();
    let mut event = sample("a", t);
    event["breadcrumbs"] = json!(vec![
        json!({"category":"test","at":stamp(t),"action":"repeated"});
        40
    ]);
    app.receive(&s, "tide", event).await.unwrap();
    app.work(t).await.unwrap();
    let reader = app.auth("fixture", false, "qa").await.unwrap();
    let i: String = scalar("SELECT id FROM issues")
        .fetch_one(app.db())
        .await
        .unwrap();
    let mut args = json!({"project_id":"tide","issue_id":i,"max_bytes":1024});
    let page = app.op(&reader, "get_context", args.clone()).await.unwrap();
    assert!(page.to_string().len() <= 1024);
    assert_eq!(page["truncated"], true);
    args["cursor"] = page["next_cursor"].clone();
    let next = app.op(&reader, "get_context", args.clone()).await.unwrap();
    assert_ne!(page["facts"][0]["ref"], next["facts"][0]["ref"]);
    assert_eq!(page["snapshot_id"], next["snapshot_id"]);
    args["max_bytes"] = json!(2000);
    assert_eq!(
        app.op(&reader, "get_context", args).await.unwrap_err().0,
        410
    );
    app.db().close().await;
}
#[tokio::test]
async fn rotation_and_migration_guard() {
    let (dir, app, _s) = rig().await;
    let admin = app.auth("fixture", false, "qa").await.unwrap();
    let mut spec = json!({"actor_id":"test","role":"agent","owner":"qa"});
    let first = app.issue_key(&admin, "tide", &spec).await.unwrap();
    spec["rotate"] = json!(true);
    let second = app.issue_key(&admin, "tide", &spec).await.unwrap();
    assert!(
        app.auth(first["token"].as_str().unwrap(), false, "1")
            .await
            .is_err()
    );
    assert!(
        app.auth(second["token"].as_str().unwrap(), false, "2")
            .await
            .is_ok()
    );
    q("PRAGMA user_version=9").execute(app.db()).await.unwrap();
    app.db().close().await;
    drop(app);
    assert!(Store::open(dir.path()).await.is_err());
}

#[tokio::test]
async fn immutable_manifests_and_attempt_history() {
    let (_dir, app, sender) = rig().await;
    let publisher = Actor {
        role: "publisher".into(),
        ..sender
    };
    let mut m = json!({"project_id":"tide","schema_version":1,"build_id":"build-1","release":"1.0","platform":"windows-x64",
        "ci":{"provider":"smelter","instance":"ci","project":"tide","run_id":"r1","attempt_id":"a1"},
        "package":{"name":"game.exe","size":12,"sha256":"a".repeat(64)},
        "modules":[{"name":"game.exe","pdb_guid":"a".repeat(32),"pdb_age":1}],
        "sources":[{"kind":"lode","root":"assets","depot":"tide","instance":"local","revision":45}]});
    assert_eq!(
        app.register(&publisher, "other", m.clone())
            .await
            .unwrap_err()
            .0,
        404
    );
    assert_eq!(
        app.register(&publisher, "tide", m.clone()).await.unwrap()["created"],
        true
    );
    assert_eq!(
        app.register(&publisher, "tide", m.clone()).await.unwrap()["created"],
        false
    );
    m["package"]["sha256"] = json!("b".repeat(64));
    assert_eq!(
        app.register(&publisher, "tide", m.clone())
            .await
            .unwrap_err()
            .0,
        409
    );
    m["build_id"] = json!("build-2");
    m["modules"][0]["pdb_age"] = json!(2);
    assert_eq!(
        app.register(&publisher, "tide", m.clone())
            .await
            .unwrap_err()
            .0,
        409
    );
    m["ci"]["attempt_id"] = json!("a2");
    m["previous"] = json!("build-1");
    app.register(&publisher, "tide", m.clone()).await.unwrap();
    for b in ["build-1", "build-2"] {
        app.channel(&publisher, "tide", &json!({"channel":"qa","build_id":b}))
            .await
            .unwrap();
    }
    let old = app.build_info("tide", "build-1").await.unwrap();
    let new = app.build_info("tide", "build-2").await.unwrap();
    assert_eq!(old["package"]["sha256"], "a".repeat(64));
    assert_eq!(old["ci"]["attempt_id"], "a1");
    assert_eq!(new["ci"]["attempt_id"], "a2");
    assert_eq!(old["has_lode"], true);
    assert_ne!(old["modules"][0]["debug_id"], new["modules"][0]["debug_id"]);
    assert_eq!(old["assignments"][0]["seq"], 1);
    assert_eq!(new["assignments"][0]["seq"], 2);
    assert!(old["channel"].is_null());
    assert!(app.build_info("other", "build-1").await.is_err());
    m["ci"]["url"] = json!("https://example.invalid");
    assert_eq!(
        app.register(&publisher, "tide", m).await.unwrap_err().0,
        400
    );
}

#[tokio::test]
async fn damaged_or_unsupported_dump_does_not_block_events() {
    let (dir, app, sender) = rig().await;
    let mut event = sample("damaged", now());
    event["attachments"] =
        json!([{"file_id":"dump","kind":"minidump","sha256":hash("MDMP"),"size":4}]);
    app.receive(&sender, "tide", event).await.unwrap();
    let path = dir.path().join("broken");
    std::fs::write(&path, b"MDMP").unwrap();
    app.put("tide", "damaged", "dump", &path).await.unwrap();
    app.work(now()).await.unwrap();
    let tr = app.trace("tide", "damaged").await.unwrap();
    let expected = if cfg!(all(
        target_os = "windows",
        target_arch = "x86_64",
        target_env = "msvc"
    )) {
        "invalid_dump"
    } else {
        "unsupported_platform"
    };
    assert_eq!(tr["status"], expected, "{tr}");
    app.receive(&sender, "tide", sample("next", now()))
        .await
        .unwrap();
    app.work(now()).await.unwrap();
    assert_eq!(
        scalar::<_, String>("SELECT state FROM events WHERE id='next'")
            .fetch_one(app.db())
            .await
            .unwrap(),
        "complete"
    );
}
