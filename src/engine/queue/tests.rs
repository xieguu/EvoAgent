use super::*;

#[test]
fn history_does_not_change_queue_indices_or_trigger_idle_commits() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let app = App::open_sandbox(temp.path().to_owned())?;
    app.change(|s| {
        let worker = s.team[1].clone();
        for _ in 0..128 {
            let id = s.job(
                &worker,
                "completed".into(),
                "direct",
                None,
                None,
                false,
                None,
            );
            s.get_mut(id)?.status = "done".into();
        }
        Ok(())
    })?;
    let mut view = app.snapshot();
    assert!(tick(&app)?.is_none());
    assert_eq!(app.snapshot().revision, view.revision);
    let lead = view.team[0].clone();
    let worker = view.team[1].clone();
    view.job(
        &lead,
        "summary".into(),
        "summary",
        Some(77),
        None,
        false,
        None,
    );
    let last = view.job(&worker, "job".into(), "worker", Some(77), None, false, None);
    assert_eq!(next_job(&view, false, 2), Some(129));
    view.get_mut(last)?.status = "running".into();
    assert_eq!(next_job(&view, false, 2), None);
    view.get_mut(last)?.status = "done".into();
    assert_eq!(next_job(&view, false, 2), Some(128));
    Ok(())
}

#[test]
fn parallelism_respects_member_slots_and_shared_worktree_writers() -> Result<()> {
    let mut s = State::default();
    let a = s.team[1].clone();
    let b = s.team[2].clone();
    let first = s.job(&a, "write".into(), "worker", Some(42), None, true, None);
    s.get_mut(first)?.status = "running".into();
    s.job(&a, "same member".into(), "direct", None, None, false, None);
    s.job(
        &b,
        "shared tree".into(),
        "worker",
        Some(42),
        None,
        true,
        None,
    );
    s.job(
        &b,
        "separate worktree".into(),
        "direct",
        None,
        None,
        true,
        None,
    );
    assert_eq!(next_job(&s, false, 1), None);
    assert_eq!(next_job(&s, false, 2), Some(3));
    s.get_mut(first)?.status = "done".into();
    assert_eq!(next_job(&s, false, 2), Some(1));
    Ok(())
}

#[test]
fn quiet_hours_hold_iteration_but_allow_manual_work_and_research() {
    let mut s = State {
        auto: true,
        ..State::default()
    };
    assert!(!auto_due(&s, true));
    assert!(auto_due(&s, false));
    s.next_phase = "research".into();
    assert!(auto_due(&s, true));
    s.cycles.push(Cycle {
        id: 1,
        phase: "iteration".into(),
        started: 1,
        ended: None,
        status: "running".into(),
        step: "plan".into(),
        workspace: None,
    });
    let lead = s.team[0].clone();
    s.job(&lead, "plan".into(), "plan", None, Some(1), false, None);
    assert_eq!(next_job(&s, true, 4), None);
    s.job(&lead, "manual".into(), "direct", None, None, false, None);
    assert_eq!(next_job(&s, true, 4), Some(1));
    assert_eq!(next_job(&s, false, 4), Some(0));
    s.cycles[0].phase = "research".into();
    assert_eq!(next_job(&s, true, 4), Some(0));
}
