use super::*;
use crate::startup::open_project;

#[test]
fn archives_and_restores_only_in_the_application_session() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let target = temp.path().join("Demo 项目");
    let legacy = target.join("@小羽");
    fs::create_dir_all(&legacy)?;
    fs::write(legacy.join("member.json"), "user file")?;
    let config = temp.path().join("config.json");
    let data = temp.path().join("data");
    let session = temp.path().join("session/Demo 项目");
    let app = open_project(&config, data.clone(), Some(&target))?;
    restore_folders(&app)?;
    assert!(session.join("@小羽/member.json").is_file());
    assert!(session.join("@星野/member.json").is_file());
    let id = app.change(|s| {
        let worker = s.team[1].clone();
        let id = s.job(&worker, "检查".into(), "direct", None, None, false, None);
        let job = s.get_mut(id)?;
        job.ended = Some(now());
        job.status = "done".into();
        job.output = "结果".into();
        let studio = s.job(
            &worker,
            "独立任务".into(),
            "studio",
            None,
            None,
            false,
            None,
        );
        s.get_mut(studio)?.ended = Some(now());
        Ok(id)
    })?;
    archive(&app, id)?;
    let task = session.join(format!("@小羽/task-{id}.json"));
    let bytes = fs::read(&task)?;
    assert_eq!(serde_json::from_slice::<Value>(&bytes)?["reply"], "结果");
    fs::remove_file(&task)?;
    drop(app);
    let app = open_project(&config, data, None)?;
    restore_folders(&app)?;
    sync_order(&app)?;
    assert_eq!(fs::read(task)?, bytes);
    assert_eq!(fs::read_dir(session.join("@小羽"))?.count(), 2);
    assert_eq!(fs::read_dir(&target)?.count(), 1);
    assert_eq!(fs::read_dir(&legacy)?.count(), 1);
    assert_eq!(fs::read_to_string(legacy.join("member.json"))?, "user file");
    Ok(())
}

#[test]
fn project_name_cannot_escape_and_sessions_cannot_overlap_the_target() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let config = temp.path().join("config.json");
    let target = temp.path().join("target");
    fs::create_dir(&target)?;
    let target = target.canonicalize()?;
    for name in [
        "",
        " ",
        ".",
        "..",
        "../target",
        r"..\target",
        "/absolute",
        r"D:\other",
        "file:stream",
        "NUL.txt",
        "com1",
        "trailing.",
        "name ",
        "line\nbreak",
    ] {
        assert!(
            session::prepare(&config, name, &target).is_err(),
            "{name:?}"
        );
    }
    assert!(!temp.path().join("session").exists());
    assert!(session::prepare(&target.join("config.json"), "Demo", &target).is_err());
    assert_eq!(fs::read_dir(&target)?.count(), 0);
    let nested = temp.path().join("session/nested");
    fs::create_dir_all(&nested)?;
    assert!(session::prepare(&config, "Demo", &nested.canonicalize()?).is_err());
    assert!(!temp.path().join("session/Demo").exists());
    Ok(())
}

#[test]
fn different_projects_with_the_same_name_do_not_share_member_ids() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let a = temp.path().join("one/Demo");
    let b = temp.path().join("two/Demo");
    fs::create_dir_all(&a)?;
    fs::create_dir_all(&b)?;
    let app = open_project(
        &temp.path().join("one.json"),
        temp.path().join("data1"),
        Some(&a),
    )?;
    restore_folders(&app)?;
    let original = temp.path().join("session/Demo/@星野/member.json");
    let before = fs::read(&original)?;
    drop(app);
    let other_config = temp.path().join("two.json");
    let result = open_project(&other_config, temp.path().join("data2"), Some(&b));
    assert!(result.err().unwrap().to_string().contains("已绑定其他项目"));
    assert!(!other_config.exists());
    assert_eq!(fs::read(original)?, before);
    assert_eq!(fs::read_dir(a)?.count(), 0);
    assert_eq!(fs::read_dir(b)?.count(), 0);
    Ok(())
}

#[test]
fn failed_project_rename_keeps_the_original_session() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let target = temp.path().join("Demo");
    fs::create_dir(&target)?;
    let app = open_project(
        &temp.path().join("config.json"),
        temp.path().join("data"),
        Some(&target),
    )?;
    restore_folders(&app)?;
    let existing = temp.path().join("session/Occupied");
    fs::create_dir(&existing)?;
    fs::write(existing.join("keep.txt"), "original")?;
    let _guard = app.folder_lock.lock().unwrap();
    for invalid in ["../target", "Occupied"] {
        assert!(session::rename_with_config(&app, invalid, || panic!("must not persist")).is_err());
    }
    let result = session::rename_with_config(&app, "New", || anyhow::bail!("config unavailable"));
    assert_eq!(result.unwrap_err().to_string(), "config unavailable");
    assert_eq!(fs::read_to_string(existing.join("keep.txt"))?, "original");
    assert!(session::current(&app)?.join("@星野/member.json").is_file());
    assert!(!temp.path().join("session/New").exists());
    assert_eq!(fs::read_dir(target)?.count(), 0);
    Ok(())
}
