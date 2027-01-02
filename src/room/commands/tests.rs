use super::*;
use crate::room::{blocked, complete, context, restore};
use serde_json::json;
use std::fs;
fn message(id: &str) -> Command {
    Command {
        request_id: id.into(),
        text: id.into(),
        target: "*".into(),
        ..Default::default()
    }
}

#[test]
fn prior_stage_visible_to_later_stage_only() -> Result<()> {
    let mut s = State::default();
    s.team[0].stage = 10;
    s.team[1].stage = 2;
    s.team[2].stage = 2;
    enqueue(&mut s, message("first"))?;
    let a = s.jobs[0].id;
    s.get_mut(a)?.output = "early result".into();
    s.get_mut(a)?.status = "done".into();
    complete(&mut s, a);
    enqueue(&mut s, message("later topic"))?;
    assert!(!context(&s, &s.jobs[1]).contains("early result"));
    let history = context(&s, &s.jobs[2]);
    assert!(history.contains("early result") && !history.contains("later topic"));
    assert_eq!(s.jobs[2].member_id, LEAD_ID);
    Ok(())
}

#[test]
fn conversation_never_inherits_worktree_or_task_context() -> Result<()> {
    let mut s = State::default();
    s.room.policy.permission = Permission::Worktree;
    s.room.policy.curl_write = true;
    enqueue(
        &mut s,
        Command {
            mode: Some(Mode::Task),
            ..message("private task")
        },
    )?;
    enqueue(&mut s, message("hello"))?;
    assert!(s.jobs[..3].iter().all(|j| j.edit));
    for j in &s.jobs[3..] {
        assert!(!j.edit && !j.api_write && j.role == "discussion");
        assert!(context(&s, j).is_empty());
    }
    assert!(enqueue(
        &mut s,
        Command {
            edit: Some(true),
            ..message("deny")
        }
    )
    .is_err());
    assert_eq!(s.jobs.len(), 6);
    Ok(())
}

#[test]
fn malformed_legacy_delivery_flags_never_enqueue_a_post() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for (sending, job) in [(json!("true"), json!(0)), (json!(false), json!("42"))] {
        let mut state = State::default();
        let old = json!({"root":dir.path(),"queue":[{"key":"a","member":"worker-1",
            "topic":"不要重复发送","sending":sending,"job":job}]});
        fs::write(dir.path().join("shared-room.json"), old.to_string())?;
        let result = restore(&mut state, dir.path(), dir.path());
        assert!(result.is_err());
        assert!(state.jobs.is_empty());
        assert!(!state.room.imported);
    }
    Ok(())
}

#[test]
fn uncertain_legacy_posts_are_held_and_shared_round_keys_remain_valid() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut state = State::default();
    let old = json!({"root":dir.path(),"queue":[
        {"member":"worker-1","key":"unknown","topic":"状态缺失"},
        {"member":"worker-1","key":"sent","topic":"已有编号","job":42,"sending":false},
        {"member":"worker-1","key":"group","topic":"第一条","sending":false},
        {"member":"worker-2","key":"group","topic":"第二条","sending":false}
    ]});
    fs::write(dir.path().join("shared-room.json"), old.to_string())?;
    restore(&mut state, dir.path(), dir.path())?;
    restore(&mut state, dir.path(), dir.path())?;
    let prompts: Vec<_> = state.jobs.iter().map(|j| j.prompt.as_str()).collect();
    assert_eq!(prompts, ["第一条", "第二条"]);
    assert_eq!(
        state
            .room
            .items
            .iter()
            .filter(|i| i.kind == "error")
            .count(),
        2
    );
    Ok(())
}

#[test]
fn interrupted_legacy_posts_are_matched_once() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut s = State::default();
    let m = s.team[0].clone();
    let id = s.job(
        &m,
        "[EvoAgent 共有会话 / reply / key1]\nold".into(),
        "direct",
        None,
        None,
        false,
        None,
    );
    let old = json!({"root":dir.path(),"serial":1,"items":[{"id":1,"author":"我","text":"old","audience":null,"kind":"user"}],
        "queue":[{"key":"key1","round":"prior","member":"lead-1","kind":"reply","topic":"new","sending":true,"job":0},
        {"key":"key2","member":"worker-1","kind":"reply","topic":"ambiguous","sending":true,"job":0},
        {"key":"key3","member":"worker-2","kind":"reply","topic":"unsent","sending":false,"job":0}]});
    fs::write(dir.path().join("shared-room.json"), old.to_string())?;
    for _ in 0..2 {
        restore(&mut s, dir.path(), dir.path())?;
    }
    assert_eq!(s.jobs.len(), 2);
    assert_eq!(s.get(id)?.role, "discussion");
    assert_eq!(s.get(id)?.prompt, "new");
    assert_eq!(s.jobs[1].prompt, "unsent");
    assert_eq!(s.room.items.iter().filter(|i| i.kind == "error").count(), 1);
    Ok(())
}
#[test]
fn setting_changes_do_not_expand_queued_permissions() -> Result<()> {
    let mut s = State::default();
    enqueue(
        &mut s,
        Command {
            mode: Some(Mode::Task),
            edit: Some(true),
            target: LEAD_ID.into(),
            ..message("text only")
        },
    )?;
    s.room.policy.curl_write = true;
    assert!(!s.jobs[0].edit && !s.jobs[0].api_write);
    assert!(!s.room.items[0].edit && s.room.items[0].single);
    Ok(())
}

#[test]
fn timer_recognition_and_replay() -> Result<()> {
    assert_eq!(
        minutes_after("各自查询 Moltbook 论坛的信息，1 分钟后发总结", 0)?,
        1
    );
    assert_eq!(minutes_after("二十一分钟后回复", 0)?, 21);
    assert_eq!(minutes_after("一分钟后会怎么样", 0)?, 0);
    assert_eq!(minutes_after("1分钟后发总结", 4)?, 4);
    assert!(minutes_after("1.5分钟后发总结", 0).is_err());
    assert!(minutes_after("", 1441).is_err());
    let mut s = State::default();
    enqueue(
        &mut s,
        Command {
            target: LEAD_ID.into(),
            delay_minutes: 1,
            ..message("delayed")
        },
    )?;
    let j = &mut s.jobs[0];
    let id = j.id;
    j.status = "done".into();
    j.ended = Some(now());
    j.output = "the answer".into();
    complete(&mut s, id);
    assert!(s.room.outbox.contains(&id));
    let mut s: State = serde_json::from_str(&serde_json::to_string(&s)?)?;
    s.get_mut(id)?.delivery.as_mut().unwrap().due = now() - 1;
    s.mode = "paused".into();
    complete(&mut s, id);
    assert!(s.room.outbox.contains(&id));
    s.mode = "ready".into();
    complete(&mut s, id);
    complete(&mut s, id);
    assert!(s.room.outbox.is_empty());
    assert_eq!(
        s.room
            .items
            .iter()
            .filter(|item| item.job == id && item.text == "the answer")
            .count(),
        1
    );
    Ok(())
}
#[test]
fn stage_barrier_across_rounds_and_selection() -> Result<()> {
    let mut s = State::default();
    let mut c = message("start");
    c.passes = Some(2);
    c.members = Some(vec![LEAD_ID.into(), "worker-1".into()]);
    c.delay_minutes = 1;
    enqueue(&mut s, c)?;
    assert_eq!(s.jobs.len(), 4);
    for a in &s.jobs[2..] {
        for b in &s.jobs[..2] {
            assert!(blocked(a, b));
            assert!(!blocked(b, a));
            assert_eq!(b.delivery.as_ref().unwrap().due, 0);
            assert!(a.delivery.as_ref().unwrap().due > now());
        }
    }
    assert!(enqueue(
        &mut s,
        Command {
            members: Some(vec![LEAD_ID.into(), LEAD_ID.into()]),
            ..message("duplicate")
        }
    )
    .is_err());
    assert!(enqueue(
        &mut s,
        Command {
            read_files: true,
            ..message("blocked")
        }
    )
    .is_err());
    s.room.policy.network = false;
    assert!(enqueue(&mut s, message("查询 Moltbook")).is_err());
    Ok(())
}
