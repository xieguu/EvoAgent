use super::*;
use crate::members::restore_folders;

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
    assert!(catalog.warnings.is_empty(), "{:?}", catalog.warnings);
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
