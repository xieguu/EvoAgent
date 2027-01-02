use super::*;
use crate::studio;
use axum::body::Body;
use serde_json::Value;
use std::{fs, path::Path};

fn setup(tmp: &Path) -> Result<(Arc<WebHost>, PathBuf, PathBuf)> {
    let a = tmp.join("CLI");
    let b = tmp.join("3D");
    fs::create_dir(&a)?;
    fs::create_dir(&b)?;
    let catalog = Catalog::new(tmp.join("config.json"), tmp.join("old"), false)?;
    Ok((Arc::new(WebHost::new(catalog)), a, b))
}

#[tokio::test]
async fn state_excludes_history_and_pending_output_without_changing_storage() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (host, root, _) = setup(temp.path())?;
    let app = host.catalog.open(&root)?;
    let id = app.change(|s| {
        let member = s.team[0].clone();
        let id = s.job(
            &member,
            "scheduled".into(),
            "direct",
            None,
            None,
            false,
            None,
        );
        s.get_mut(id)?.output = "not yet visible".into();
        s.room.outbox.insert(id);
        let mut plan = json!(studio::Run::default());
        plan["members"] = json!([member]);
        s.studio.push(serde_json::from_value(plan)?);
        Ok(id)
    })?;
    let stored = json!(app.snapshot());
    let mut expected = stored.clone();
    let room = expected.as_object_mut().unwrap().remove("room").unwrap();
    expected["studio"][0]["members"] = json!([]);
    expected["jobs"][0]["output"] = json!("");
    let req = Request::get("/api/state").body(Body::empty())?;
    let res = project_api(app.clone()).oneshot(req).await?;
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(res.into_body(), 1024 * 1024).await?;
    let response: Value = serde_json::from_slice(&bytes)?;
    assert_eq!(response["state"], expected);
    assert_eq!(response["waiting"], json!([id]));
    assert_eq!(response["settings"]["policy"], room["policy"]);
    assert_eq!(json!(app.snapshot()), stored);
    Ok(())
}

#[tokio::test]
async fn room_history_pages_keep_order_totals_and_independent_view_tokens() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (host, root, _) = setup(temp.path())?;
    let app = host.catalog.open(&root)?;
    app.change(|s| {
        s.room = serde_json::from_value(json!({
            "serial": 6,
            "items": (1..=6).map(|id| json!({"id":id,"text":format!("message {id}")})).collect::<Vec<_>>(),
        }))?;
        Ok(())
    })?;
    let api = project_api(app);
    let get = |path: &str| {
        api.clone()
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
    };
    let read = |response: Response| async move {
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024).await?;
        Ok::<Value, anyhow::Error>(serde_json::from_slice(&bytes)?)
    };
    let before = read(get("/api/room?limit=2").await?).await?;
    assert_eq!(before["total"], 6);
    assert_eq!(before["items"][0]["id"], 5);
    for id in [2, 5] {
        let command = json!({"requestId":format!("hide-{id}"), "id":id});
        let request = Request::post("/api/room/hide")
            .header("content-type", "application/json")
            .body(Body::from(command.to_string()))?;
        assert_eq!(api.clone().oneshot(request).await?.status(), StatusCode::OK);
    }
    let visible = read(get("/api/room?limit=2").await?).await?;
    assert_eq!(visible["total"], 4);
    assert_eq!(visible["items"][0]["id"], 4);
    assert_eq!(visible["items"][1]["id"], 6);
    let token = visible["token"].as_str().unwrap();
    let same = format!("/api/room?limit=2&revision={token}");
    assert_eq!(get(&same).await?.status(), StatusCode::NO_CONTENT);
    let hidden = read(get(&format!("{same}&hidden=true")).await?).await?;
    assert_eq!(hidden["total"], 2);
    assert_eq!(hidden["items"][0]["id"], 2);
    assert_eq!(hidden["items"][1]["id"], 5);
    let more = read(get(&format!("/api/room?limit=60&revision={token}")).await?).await?;
    assert_eq!(more["items"].as_array().unwrap().len(), 4);
    assert_eq!(more["items"][0]["id"], 1);
    Ok(())
}

#[tokio::test]
async fn repeated_room_request_does_not_commit_or_rewrite_member_files() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let (host, root, _) = setup(tmp.path())?;
    let app = host.catalog.open(&root)?;
    members::restore_folders(&app)?;
    let api = project_api(app.clone());
    let payload = json!({
        "requestId":"order-1",
        "stages":[{"id":"lead-1","stage":2},{"id":"worker-1","stage":1},{"id":"worker-2","stage":1}]
    });
    let order = || {
        Request::post("/api/room/order")
            .header("content-type", "application/json")
            .body(Body::from(payload.to_string()))
    };
    assert_eq!(
        api.clone().oneshot(order()?).await?.status(),
        StatusCode::OK
    );
    let saved = app.snapshot();
    assert_eq!(saved.team[0].stage, 2);
    let file = app.session_dir().join("@星野/member.json");
    let mut copy = fs::read(&file)?;
    copy.push(b'\n');
    fs::write(&file, &copy)?;

    assert_eq!(
        api.clone().oneshot(order()?).await?.status(),
        StatusCode::OK
    );
    let poll =
        Request::get(format!("/api/state?revision={}", saved.revision)).body(Body::empty())?;
    assert_eq!(api.oneshot(poll).await?.status(), StatusCode::NO_CONTENT);
    assert_eq!(app.snapshot().events, saved.events);
    assert_eq!(fs::read(&file)?, copy);
    assert_eq!(fs::read_dir(&root)?.count(), 0);
    Ok(())
}

#[tokio::test]
async fn switching_waits_for_idle_and_rejects_stale_browser_writes() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let (host, a, b) = setup(tmp.path())?;
    host.switch(a.clone(), None).await?;
    let token = {
        let slot = host.active.read().await;
        let first = slot.as_ref().unwrap();
        first.app.change(|s| {
            s.mode = "paused".into();
            let member = s.team[1].clone();
            let id = s.job(&member, "example".into(), "direct", None, None, false, None);
            s.get_mut(id)?.status = "running".into();
            Ok(())
        })?;
        first.token.clone()
    };
    assert!(host.switch(b.clone(), Some(token.clone())).await.is_err());
    assert!(!tmp.path().join("session/3D").exists());
    {
        let slot = host.active.read().await;
        let first = slot.as_ref().unwrap();
        assert_eq!(first.app.root, a.canonicalize()?);
        first.app.change(|s| {
            s.jobs[0].status = "queued".into();
            Ok(())
        })?;
    }
    host.switch(b.clone(), Some(token.clone())).await?;
    assert!(host.switch(a.clone(), Some(token.clone())).await.is_err());
    let request = Request::post("/api/memory")
        .header(PROJECT, &token)
        .header("content-type", "application/json")
        .body(Body::from(r#"{"text":"wrong project"}"#))?;
    let response = dispatch(Shared(host.clone()), request).await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert!(host
        .active
        .read()
        .await
        .as_ref()
        .unwrap()
        .app
        .snapshot()
        .jobs
        .is_empty());
    assert_eq!(host.catalog.initial()?, Some(b.canonicalize()?));
    host.switch(a.clone(), None).await?;
    let slot = host.active.read().await;
    let active = slot.as_ref().unwrap();
    assert_eq!(active.app.snapshot().jobs[0].status, "queued");
    assert_ne!(active.token, token);
    Ok(())
}

#[tokio::test]
async fn failed_switch_does_not_replace_the_open_project_or_restart_pointer() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let (host, a, b) = setup(tmp.path())?;
    host.switch(a.clone(), None).await?;
    fs::create_dir(tmp.path().join("session/3D"))?;
    assert!(host.switch(b, None).await.is_err());
    assert_eq!(host.catalog.initial()?, Some(a.canonicalize()?));
    let slot = host.active.read().await;
    let active = slot.as_ref().unwrap();
    assert_eq!(active.app.root, a.canonicalize()?);
    assert!(!active.scheduler.is_finished());
    active.app.change(|s| {
        s.event("still open");
        Ok(())
    })?;
    Ok(())
}

fn settings(name: &str) -> Result<settings::Settings> {
    let mut doc: Value = serde_json::from_str(include_str!("../../../config.example.json"))?;
    let fields = doc.as_object_mut().unwrap();
    for key in [
        "project_root",
        "api_endpoint",
        "api_model",
        "api_key_env",
        "moltbook",
    ] {
        fields.remove(key);
    }
    doc["project_name"] = json!(name);
    doc["iteration_goal"] = json!("preserved");
    Ok(serde_json::from_value(doc)?)
}

#[tokio::test]
async fn late_rename_collision_reopens_the_original_without_overwriting_files() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let (host, root, _) = setup(tmp.path())?;
    let app = host.catalog.open(&root)?;
    let before = fs::read(&app.config_path)?;
    let plan = settings::Rename::prepare(&app, settings("Reserved")?)?;
    drop(app);
    // A different directory appeared between checking the name and releasing redb.
    let occupied = tmp.path().join("session/Reserved");
    fs::create_dir(&occupied)?;
    fs::write(occupied.join("keep.txt"), "user data")?;
    let reopened = plan.execute()?;
    assert!(reopened.saved.is_err());
    assert_eq!(reopened.app.config().project_name, "CLI");
    assert_eq!(fs::read(&reopened.app.config_path)?, before);
    assert_eq!(fs::read_to_string(occupied.join("keep.txt"))?, "user data");
    reopened.app.change(|s| {
        s.mode = "paused".into();
        Ok(())
    })?;
    drop(reopened);
    assert_eq!(host.catalog.open(&root)?.snapshot().mode, "paused");
    Ok(())
}

#[tokio::test]
async fn rename_rejects_registered_worktrees_before_stopping_the_scheduler() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let (host, root, _) = setup(tmp.path())?;
    host.switch(root, None).await?;
    let old = tmp.path().join("session/CLI");
    let config = fs::read(old.join("config.json"))?;
    let token = {
        let active = host.active.read().await;
        let project = active.as_ref().unwrap();
        let work = project.app.data.join("worktrees/task-1");
        fs::create_dir_all(&work)?;
        fs::write(work.join(".git"), "registered fixture")?;
        project.app.change(|s| {
            let member = s.team[1].clone();
            let id = s.job(
                &member,
                "existing".into(),
                "direct",
                None,
                None,
                true,
                Some(work.to_string_lossy().into_owned()),
            );
            s.get_mut(id)?.status = "done".into();
            Ok(())
        })?;
        project.token.clone()
    };
    let failed = host
        .save_settings(HeaderMap::new(), settings("Renamed")?)
        .await
        .unwrap_err();
    assert!(failed.to_string().contains("Git 工作树"));
    assert!(old.join("worktrees/task-1/.git").exists());
    assert!(!tmp.path().join("session/Renamed").exists());
    assert_eq!(fs::read(old.join("config.json"))?, config);
    let active = host.active.read().await;
    let project = active.as_ref().unwrap();
    assert_eq!(project.token, token);
    assert!(!project.scheduler.is_finished());
    Ok(())
}

#[tokio::test]
async fn rename_closes_redb_and_moves_the_whole_session() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let (host, a, b) = setup(tmp.path())?;
    host.switch(b.clone(), None).await?;
    host.switch(a.clone(), None).await?;
    let old = tmp.path().join("session/CLI");
    fs::write(old.join("logs/1.jsonl"), "preserved")?;
    assert!(host
        .save_settings(HeaderMap::new(), settings("3D")?)
        .await
        .is_err());
    assert!(old.is_dir());
    host.save_settings(HeaderMap::new(), settings("新名字")?)
        .await?;
    assert!(!old.exists());
    let new = tmp.path().join("session/新名字");
    for file in [
        "config.json",
        "state.redb",
        "@小羽/member.json",
        "logs/1.jsonl",
    ] {
        assert!(new.join(file).is_file(), "{file}");
    }
    host.switch(b, None).await?;
    host.switch(a, None).await?;
    let slot = host.active.read().await;
    let app = &slot.as_ref().unwrap().app;
    assert_eq!(app.data, new.canonicalize()?);
    assert_eq!(app.config().iteration_goal, "preserved");
    Ok(())
}
