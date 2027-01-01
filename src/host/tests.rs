use super::*;
use axum::body::Body;
use serde_json::Value;
use std::path::Path;

fn setup(tmp: &Path) -> Result<(Arc<WebHost>, PathBuf, PathBuf)> {
    let a = tmp.join("CLI");
    let b = tmp.join("3D");
    fs::create_dir(&a)?;
    fs::create_dir(&b)?;
    let catalog = Catalog::new(tmp.join("config.json"), tmp.join("old"), false)?;
    Ok((Arc::new(WebHost::new(catalog)), a, b))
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
    let mut doc: Value = serde_json::from_str(include_str!("../../config.example.json"))?;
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
