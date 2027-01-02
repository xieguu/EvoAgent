use super::*;
use crate::members::restore_folders;

fn legacy_db(file: &Path, root: &Path, state: &[u8]) -> Result<()> {
    let db = redb::Database::create(file)?;
    let tx = db.begin_write()?;
    {
        let mut table = tx.open_table(TABLE)?;
        table.insert("root", root.canonicalize()?.to_string_lossy().as_bytes())?;
        table.insert("state", state)?;
    }
    tx.commit()?;
    Ok(())
}

#[test]
fn invalid_state_is_rejected_before_publishing_and_can_be_repaired() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("Repair");
    let data = tmp.path().join("old");
    fs::create_dir(&root)?;
    fs::create_dir(&data)?;
    let file = data.join("state.redb");
    legacy_db(&file, &root, b"{invalid")?;
    let original = fs::read(&file)?;
    let catalog = Catalog::new(tmp.path().join("config.json"), data, false)?;
    let error = catalog
        .open(&root)
        .err()
        .context("unexpected empty import")?;
    assert_eq!(fs::read(&file)?, original);
    assert!(
        !tmp.path().join("session/Repair").exists(),
        "a broken state was published"
    );
    assert!(format!("{error:#}").contains("state.redb"), "{error:#}");
    let restored = crate::model::State {
        mode: "paused".into(),
        ..Default::default()
    };
    legacy_db(&file, &root, &serde_json::to_vec(&restored)?)?;
    assert_eq!(catalog.open(&root)?.snapshot().mode, "paused");
    Ok(())
}

#[test]
fn incomplete_legacy_import_never_replaces_a_backup_with_blank_state() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("Demo");
    let old = tmp.path().join("old");
    fs::create_dir(&project)?;
    fs::create_dir(&old)?;
    let catalog = Catalog::new(tmp.path().join("config.json"), old.clone(), false)?;
    let root = project.canonicalize()?;
    let saved = crate::model::State {
        mode: "paused".into(),
        ..Default::default()
    };
    let source = old.join("state.redb");
    legacy_db(&source, &root, &serde_json::to_vec(&saved)?)?;
    let original = fs::read(&source)?;

    // An older launcher could leave a marked directory and an empty redb
    // before committing its configuration. Neither copy can be discarded.
    session::prepare(&catalog.config, "Demo", &root)?;
    let partial = session::path(&catalog.config, "Demo");
    let stale = partial.join("state.redb");
    drop(redb::Database::create(&stale)?);
    let before = fs::read(&stale)?;
    let error = catalog.open(&root).err().context("opened an empty state")?;
    let message = format!("{error:#}");
    assert!(
        message.contains("未完成") && message.contains("Demo"),
        "{message}"
    );
    assert!(!partial.join("config.json").exists());
    assert_eq!(fs::read(&stale)?, before);
    assert_eq!(fs::read(&source)?, original);

    fs::rename(&partial, tmp.path().join("backup"))?;
    assert_eq!(catalog.open(&root)?.snapshot().mode, "paused");
    assert_eq!(fs::read(&source)?, original);
    Ok(())
}

#[test]
fn replacing_a_legacy_backup_updates_its_owner_before_open() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let a = tmp.path().join("A");
    let b = tmp.path().join("B");
    let data = tmp.path().join("legacy");
    for dir in [&a, &b, &data] {
        fs::create_dir(dir)?;
    }
    let file = data.join("state.redb");
    let history = data.join("shared-room.json");
    let state = crate::model::State {
        mode: "paused".into(),
        ..Default::default()
    };
    let bytes = serde_json::to_vec(&state)?;
    legacy_db(&file, &a, &bytes)?;
    fs::write(&history, json!({"root":a,"items":"broken"}).to_string())?;
    let catalog = Catalog::new(tmp.path().join("config.json"), data, false)?;
    assert_eq!(
        catalog.known(&mut Vec::new())?[0]["root"],
        json!(a.canonicalize()?)
    );
    assert!(catalog.open(&a).is_err());
    legacy_db(&file, &b, &bytes)?;
    fs::write(
        &history,
        json!({"root":b,"items":[{"id":4,"kind":"user","text":"这里是 B"}]}).to_string(),
    )?;
    let app = catalog.open(&b)?;
    let imported = app.snapshot();
    assert_eq!(imported.mode, "paused");
    assert_eq!(
        serde_json::to_value(imported.room)?["items"][0]["text"],
        "这里是 B"
    );
    assert!(!tmp.path().join("session/A").exists());
    Ok(())
}

#[test]
fn legacy_room_can_be_repaired_and_retried_without_an_empty_import() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("Demo");
    let other = tmp.path().join("Other");
    let data = tmp.path().join("legacy");
    for dir in [&root, &other, &data] {
        fs::create_dir(dir)?;
    }
    let config = tmp.path().join("config.json");
    fs::write(&config, serde_json::to_vec(&new_config(&root)?)?)?;
    let file = data.join("shared-room.json");
    fs::write(&file, "{broken")?;
    let catalog = Catalog::new(config, data, false)?;
    let mut warnings = Vec::new();
    catalog.known(&mut warnings)?;
    assert!(!warnings.is_empty());
    drop(catalog.open(&other)?);
    let dest = tmp.path().join("session/Demo");
    for broken in [
        "{broken".to_owned(),
        json!({"root":root,"items":"invalid"}).to_string(),
        json!({"root":root,"queue":[
            {"member":"worker-1","topic":"首次请求","key":"repeat","sending":false},
            {"member":"worker-1","topic":"同一请求","key":"repeat","sending":false}
        ]})
        .to_string(),
        json!({"root":root,"items":[{"id":u64::MAX}]}).to_string(),
    ] {
        fs::write(&file, &broken)?;
        let error = catalog
            .open(&root)
            .err()
            .context("invalid legacy history was silently skipped")?;
        assert!(
            format!("{error:#}").contains("shared-room.json"),
            "{error:#}"
        );
        assert_eq!(fs::read_to_string(&file)?, broken);
        assert!(!dest.join("state.redb").exists());
        assert!(!dest.join("config.json").exists());
        assert!(!dest.join("shared-room.json").exists());
        assert!(
            !dest.exists(),
            "an invalid import must not publish a session"
        );
    }
    let old = json!({"root":root,"items":[{"id":1,"kind":"user","text":"保留原会话"}]}).to_string();
    fs::write(&file, &old)?;
    for _ in 0..2 {
        let app = catalog.open(&root)?;
        let room = serde_json::to_value(app.snapshot().room)?;
        assert_eq!(room["items"][0]["text"], "保留原会话");
        assert_eq!(room["items"].as_array().unwrap().len(), 1);
    }
    warnings.clear();
    catalog.known(&mut warnings)?;
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(fs::read_to_string(file)?, old);
    assert_eq!(fs::read_dir(root)?.count(), 0);
    Ok(())
}

#[test]
fn failed_copy_does_not_publish_a_partial_database_or_consume_the_source() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("App");
    let data = tmp.path().join("old");
    fs::create_dir(&root)?;
    fs::create_dir(&data)?;
    let catalog = Catalog::new(tmp.path().join("config.json"), data.clone(), false)?;
    assert!(catalog.known(&mut Vec::new())?.is_empty());

    // A legacy backup appears after the initial project listing.
    let old = open_project(&data.join("old.json"), data.clone(), Some(&root))?;
    old.change(|s| {
        s.mode = "paused".into();
        Ok(())
    })?;
    drop(old);
    let db = fs::read(data.join("state.redb"))?;
    fs::write(data.join("logs/one.jsonl"), "saved log")?;
    fs::write(data.join("images"), "keep this file")?;
    let error = catalog
        .open(&root)
        .err()
        .context("expected invalid image directory")?;
    assert!(format!("{error:#}").contains("images"), "{error:#}");
    assert_eq!(fs::read_dir(tmp.path().join("session"))?.count(), 0);
    let projects = catalog.known(&mut Vec::new())?;
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0]["legacy"], true);
    assert_eq!(fs::read(data.join("state.redb"))?, db);

    fs::rename(data.join("images"), data.join("images.bak"))?;
    let app = catalog.open(&root)?;
    assert_eq!(app.snapshot().mode, "paused");
    assert_eq!(
        fs::read_to_string(app.data.join("logs/one.jsonl"))?,
        "saved log"
    );
    assert_eq!(
        fs::read_to_string(data.join("images.bak"))?,
        "keep this file"
    );
    assert_eq!(fs::read(data.join("state.redb"))?, db);
    assert_eq!(fs::read_dir(root)?.count(), 0);
    Ok(())
}

#[test]
fn explicit_pair_survives_manual_name_change_and_switching() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    fs::create_dir(&a)?;
    fs::create_dir(&b)?;
    let file = tmp.path().join("config.json");
    let data = tmp.path().join("data");
    let catalog = Catalog::new(file.clone(), data.clone(), true)?;
    let first = catalog.open(&a)?;
    first.change(|s| {
        s.mode = "paused".into();
        Ok(())
    })?;
    drop(first);
    let mut doc = document(&file)?;
    doc["project_name"] = json!("custom");
    fs::write(&file, serde_json::to_vec(&doc)?)?;
    for _ in 0..2 {
        let catalog = Catalog::new(file.clone(), data.clone(), true)?;
        let first = catalog.open(&a)?;
        assert_eq!(first.data, data.canonicalize()?);
        assert_eq!(first.snapshot().mode, "paused");
        drop(first);
        let second = catalog.open(&b)?;
        assert!(second.managed);
        assert_eq!(second.data, tmp.path().join("session/b").canonicalize()?);
        drop(second);
        assert_eq!(catalog.known(&mut Vec::new())?.len(), 2);
        assert_eq!(catalog.known(&mut Vec::new())?[0]["name"], "custom");
    }
    Ok(())
}

#[test]
fn managed_restart_leaves_legacy_discovery_until_the_project_list_is_needed() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let current = tmp.path().join("current");
    let old = tmp.path().join("older");
    let config = tmp.path().join("config.json");
    let data = tmp.path().join("legacy");
    fs::create_dir(&current)?;
    fs::create_dir(&old)?;
    let catalog = Catalog::new(config.clone(), data.clone(), false)?;
    let app = catalog.open(&current)?;
    catalog.remember(&app)?;
    drop(app);

    let restarted = Catalog::new(config, data.clone(), false)?;
    let app = restarted.open(&restarted.initial()?.unwrap())?;
    assert_eq!(app.root, current.canonicalize()?);
    // A legacy backup becomes available after auto-resume, before opening
    // the switcher. Looking it up must not require another process restart.
    fs::create_dir(&data)?;
    drop(open_project(&data.join("config.json"), data, Some(&old))?);
    let mut warnings = Vec::new();
    let list = restarted.known(&mut warnings)?;
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(list.len(), 2);
    assert_eq!(list[1]["root"], json!(old.canonicalize()?));
    assert_eq!(list[1]["legacy"], true);
    Ok(())
}

#[test]
fn equal_names_and_a_restart_keep_independent_stores() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let a = tmp.path().join("one/CLI");
    let b = tmp.path().join("two/CLI");
    fs::create_dir_all(&a)?;
    fs::create_dir_all(&b)?;
    let file = tmp.path().join("config.json");
    let data = tmp.path().join("data");
    let catalog = Catalog::new(file.clone(), data.clone(), false)?;
    assert!(catalog.initial()?.is_none());
    let first = catalog.open(&a)?;
    first.change_key(|s, key| {
        *key = Some((8, "private-a".into()));
        s.mode = "paused".into();
        Ok(())
    })?;
    restore_folders(&first)?;
    catalog.remember(&first)?;
    drop(first);
    let second = catalog.open(&b)?;
    restore_folders(&second)?;
    assert!(second.credential(8).is_err());
    assert_ne!(second.snapshot().mode, "paused");
    catalog.remember(&second)?;
    drop(second);
    assert!(!file.exists() && !data.exists());
    for name in ["CLI", "CLI (2)"] {
        let dir = tmp.path().join("session").join(name);
        for file in ["config.json", "state.redb", "@星野/member.json"] {
            assert!(dir.join(file).is_file());
        }
        assert!(!dir.join("session").exists());
    }
    let catalog = Catalog::new(file, data, false)?;
    assert_eq!(catalog.initial()?, Some(b.canonicalize()?));
    assert_eq!(catalog.known(&mut Vec::new())?.len(), 2);
    let first = catalog.open(&a)?;
    assert_eq!(first.snapshot().mode, "paused");
    assert_eq!(first.credential(8)?, "private-a");
    assert_eq!(fs::read_dir(&a)?.count() + fs::read_dir(&b)?.count(), 0);
    Ok(())
}

#[test]
fn unbound_launcher_imports_only_the_recorded_project_once() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("3D");
    let other = tmp.path().join("CLI");
    fs::create_dir(&root)?;
    fs::create_dir(&other)?;
    let data = tmp.path().join("legacy");
    let old = open_project(&tmp.path().join("old.json"), data.clone(), Some(&root))?;
    old.change(|s| {
        s.mode = "paused".into();
        Ok(())
    })?;
    drop(old);
    fs::write(data.join("logs/1.jsonl"), "{}")?;
    fs::create_dir_all(data.join("images/fixture"))?;
    fs::write(data.join("images/fixture/info.json"), "{}")?;
    let source = data.join("state.redb");
    let original = fs::read(&source)?;
    let catalog = Catalog::new(tmp.path().join("config.json"), data.clone(), false)?;
    let mut warnings = Vec::new();
    assert_eq!(catalog.known(&mut warnings)?.len(), 1);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(catalog.initial()?.is_none());
    let new = catalog.open(&other)?;
    assert!(!new.data.join("logs/1.jsonl").exists());
    assert_ne!(new.snapshot().mode, "paused");
    drop(new);
    let restored = catalog.open(&root)?;
    assert_eq!(restored.snapshot().mode, "paused");
    assert!(restored.data.join("logs/1.jsonl").exists());
    assert!(restored.data.join("images/fixture/info.json").exists());
    restored.change(|s| {
        s.mode = "stopped".into();
        Ok(())
    })?;
    drop(restored);
    assert_eq!(catalog.open(&root)?.snapshot().mode, "stopped");
    assert_eq!(fs::read(&source)?, original);
    Ok(())
}

#[test]
fn old_config_is_copied_only_for_its_owner_and_keeps_unknown_fields() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let a = tmp.path().join("source");
    let b = tmp.path().join("other");
    fs::create_dir(&a)?;
    fs::create_dir(&b)?;
    let file = tmp.path().join("config.json");
    let mut doc = serde_json::to_value(new_config(&a)?)?;
    doc["project_name"] = json!("原项目");
    doc["local_extension"] = json!("kept");
    doc["iteration_goal"] = json!("private-goal");
    let original = serde_json::to_vec(&doc)?;
    fs::write(&file, &original)?;
    let catalog = Catalog::new(file.clone(), tmp.path().join("data"), false)?;
    assert_eq!(catalog.initial()?, Some(a.canonicalize()?));
    let other = catalog.open(&b)?;
    assert_eq!(other.config().iteration_goal, "");
    assert!(document(&other.config_path)?
        .get("local_extension")
        .is_none());
    drop(other);
    let imported = catalog.open(&a)?;
    assert_eq!(imported.config().project_name, "原项目");
    assert_eq!(document(&imported.config_path)?["local_extension"], "kept");
    assert_eq!(fs::read(file)?, original);
    Ok(())
}

#[test]
fn refuses_unmarked_folders_and_mismatched_configuration_without_rebinding() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    fs::create_dir(&a)?;
    fs::create_dir(&b)?;
    fs::create_dir_all(tmp.path().join("session/a"))?;
    let catalog = Catalog::new(
        tmp.path().join("config.json"),
        tmp.path().join("data"),
        false,
    )?;
    assert!(catalog.open(&a).is_err());
    assert!(catalog.open(tmp.path()).is_err());
    assert!(!tmp.path().join("session/a/state.redb").exists());
    let app = catalog.open(&b)?;
    let file = app.config_path.clone();
    drop(app);
    let mut doc = document(&file)?;
    doc["project_root"] = json!(a);
    fs::write(&file, serde_json::to_vec(&doc)?)?;
    assert!(catalog.open(&b).is_err());
    assert!(!tmp.path().join("session/b (2)").exists());
    Ok(())
}

#[test]
fn damaged_sibling_is_reported_without_blocking_healthy_projects() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    fs::create_dir(&a)?;
    fs::create_dir(&b)?;
    let file = tmp.path().join("config.json");
    let catalog = Catalog::new(file.clone(), tmp.path().join("data"), false)?;
    drop(catalog.open(&a)?);
    drop(catalog.open(&b)?);
    let bad = tmp.path().join("session/a/.evo-project.json");
    fs::write(&bad, "invalid")?;
    let mut warnings = Vec::new();
    assert_eq!(catalog.known(&mut warnings)?.len(), 1);
    assert_eq!(warnings.len(), 1);
    assert!(catalog.open(&a).is_err());
    assert_eq!(fs::read_to_string(&bad)?, "invalid");
    fs::write(file, "invalid")?;
    assert_eq!(catalog.open(&b)?.root, b.canonicalize()?);
    Ok(())
}
