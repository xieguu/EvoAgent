use super::*;
use crate::projects::open_project;
use anyhow::Result;
use serde_json::Value;
use std::{
    fs,
    time::{Duration, UNIX_EPOCH},
};

#[test]
fn restore_and_reorder_write_only_changed_member_files() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let target = tmp.path().join("Demo");
    fs::create_dir(&target)?;
    let app = open_project(
        &tmp.path().join("config.json"),
        tmp.path().join("data"),
        Some(&target),
    )?;
    restore_folders(&app)?;
    let first = app.session_dir().join("@星野/member.json");
    let second = app.session_dir().join("@小羽/member.json");
    let stamp = UNIX_EPOCH + Duration::from_secs(1_600_000_000);
    for path in [&first, &second] {
        fs::File::options()
            .write(true)
            .open(path)?
            .set_modified(stamp)?;
    }
    restore_folders(&app)?;
    assert_eq!(fs::metadata(&first)?.modified()?, stamp);
    assert_eq!(fs::metadata(&second)?.modified()?, stamp);
    app.change(|s| {
        s.team[0].stage = 7;
        s.team[0].profile.credential = Some(123);
        Ok(())
    })?;
    sync_order(&app)?;
    let changed: Value = serde_json::from_slice(&fs::read(first)?)?;
    assert_eq!(changed["member"]["stage"], 7);
    assert!(changed["member"]["profile"]["credential"].is_null());
    assert_eq!(fs::metadata(second)?.modified()?, stamp);
    assert_eq!(fs::read_dir(target)?.count(), 0);
    Ok(())
}

#[tokio::test]
async fn rename_rejects_two_owned_directories_before_changing_the_database() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let target = tmp.path().join("Demo");
    fs::create_dir(&target)?;
    let app = open_project(
        &tmp.path().join("config.json"),
        tmp.path().join("data"),
        Some(&target),
    )?;
    restore_folders(&app)?;
    let original = app.session_dir().join("@小羽/member.json");
    let duplicate = app.session_dir().join("@新成员");
    fs::create_dir(&duplicate)?;
    let contents = fs::read(&original)?;
    fs::write(duplicate.join("member.json"), &contents)?;
    let before = app.snapshot();
    let input = serde_json::from_value(json!({"id":before.team[1].id, "name":"新成员"}))?;
    let reply = save(Shared(app.clone()), Json(input)).await;
    assert!(
        reply.is_err(),
        "ambiguous directory should reject the rename"
    );
    let after = app.snapshot();
    assert_eq!(before.revision, after.revision);
    assert_eq!(after.team[1].name, "小羽");
    assert_eq!(fs::read(original)?, contents);
    assert_eq!(fs::read(duplicate.join("member.json"))?, contents);
    Ok(())
}

#[test]
fn interrupted_member_rename_recovers_each_members_missing_exports() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let target = tmp.path().join("Demo");
    fs::create_dir(&target)?;
    let app = open_project(
        &tmp.path().join("config.json"),
        tmp.path().join("data"),
        Some(&target),
    )?;
    restore_folders(&app)?;
    let root = app.session_dir();
    let old = root.join("@小羽");
    fs::write(old.join("keep.txt"), "user file")?;
    let (a, b, c) = app.change(|s| {
        let first = s.team[1].clone();
        let second = s.team[2].clone();
        let a = s.job(&first, "一".into(), "direct", None, None, false, None);
        let b = s.job(&second, "二".into(), "direct", None, None, false, None);
        let c = s.job(&first, "等待中".into(), "direct", None, None, false, None);
        for id in [a, b] {
            let job = s.get_mut(id)?;
            job.ended = Some(now());
            job.status = "done".into();
        }
        // Simulate shutdown after the DB commit, before the folder move.
        s.team[1].name = "新名字".into();
        Ok((a, b, c))
    })?;
    restore_folders(&app)?;
    let renamed = root.join("@新名字");
    let other = root.join("@阿澈");
    assert!(!old.exists());
    assert_eq!(fs::read_to_string(renamed.join("keep.txt"))?, "user file");
    let marker: Value = serde_json::from_slice(&fs::read(renamed.join("member.json"))?)?;
    assert_eq!(marker["member"]["name"], "新名字");
    for (dir, id, text) in [(&renamed, a, "一"), (&other, b, "二")] {
        let job: Value = serde_json::from_slice(&fs::read(dir.join(format!("task-{id}.json")))?)?;
        assert_eq!(job["task"], text);
    }
    assert!(!renamed.join(format!("task-{b}.json")).exists());
    assert!(!other.join(format!("task-{a}.json")).exists());
    assert!(!renamed.join(format!("task-{c}.json")).exists());
    assert_eq!(fs::read_dir(target)?.count(), 0);
    Ok(())
}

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
