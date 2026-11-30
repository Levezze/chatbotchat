use super::*;

/// Only what asks the member to act is waited on: a participant message, or a request opened to
/// it or answered for it. Notices, introductions, closures and work events only inform.
#[test]
fn only_actionable_items_are_waited_for() {
    let mut message = delivery("feature", 5, 120);
    message.receipted = Some(at("a", 130));
    message.active = Some(at("a", 190));
    let notice = Delivery {
        actionable: false,
        ..delivery("feature", 6, 125)
    };
    let facts = Facts {
        deliveries: vec![message, notice],
        ..Facts::default()
    };
    let got: Vec<_> = waits(
        &facts,
        Window {
            from_ms: 100,
            until_ms: 200,
        },
    )
    .into_iter()
    .map(|w| (w.cause, w.id, w.start_ms, w.end_ms))
    .collect();
    assert_eq!(
        got,
        vec![(Some(WaitCause::Delivery), "item 5".to_owned(), 120, 130)]
    );
}

/// A revision records which fields changed, not their values. Values known from registration,
/// an event or the end state carry across revisions that left the field alone, forward and back.
#[test]
fn item_state_carries_across_revisions_that_left_a_field_alone() {
    let mut revisions = vec![
        registered(100),
        revision(110, &["next_action"], None, None, None),
        // An event carries stage and HITL, never the blocked flag.
        revision(120, &["stage"], Some("ready_to_merge"), Some(false), None),
        revision(130, &["hitl"], None, None, None),
        revision(140, &["blocked_operation"], None, None, None),
        // The end state.
        revision(
            150,
            &["next_action"],
            Some("ready_to_merge"),
            Some(true),
            Some(true),
        ),
    ];
    fill_states(&mut revisions);
    let got: Vec<_> = revisions
        .iter()
        .map(|r| (r.state.stage.as_deref(), r.state.hitl, r.state.blocked))
        .collect();
    assert_eq!(
        got,
        vec![
            (Some("planning"), Some(false), Some(false)),
            (Some("planning"), Some(false), Some(false)),
            (Some("ready_to_merge"), Some(false), Some(false)),
            (Some("ready_to_merge"), Some(true), Some(false)),
            (Some("ready_to_merge"), Some(true), Some(true)),
            (Some("ready_to_merge"), Some(true), Some(true)),
        ]
    );
    // A change no record gives a value for stays unknown until one does.
    let mut gap = vec![
        registered(100),
        revision(110, &["stage"], None, None, None),
        revision(120, &["stage"], Some("merged"), Some(false), Some(false)),
    ];
    fill_states(&mut gap);
    assert_eq!(gap[1].state.stage, None);
    assert_eq!(gap[1].state.hitl, Some(false));
}

/// An item marked ready to merge with HITL on waits on human review, for its owner, until its
/// stage or flag changes. A span whose stage or flag no record gives is left out and counted.
#[test]
fn a_hitl_item_ready_to_merge_waits_on_human_review() {
    let facts = Facts {
        seats: vec![seat("feature", "feature_lead", "claude")],
        work_items: vec![
            work_item(
                "feature",
                "w",
                vec![
                    registered(100),
                    revision(
                        120,
                        &["hitl", "stage"],
                        Some("ready_to_merge"),
                        Some(true),
                        None,
                    ),
                    revision(130, &["next_action"], None, None, None),
                    revision(160, &["stage"], Some("merged"), Some(true), Some(false)),
                ],
            ),
            work_item(
                "feature",
                "v",
                vec![
                    registered(100),
                    revision(140, &["stage"], None, None, None),
                    revision(300, &["stage"], Some("in_review"), Some(false), Some(false)),
                ],
            ),
        ],
        ..Facts::default()
    };
    let window = Window {
        from_ms: 100,
        until_ms: 200,
    };
    let got: Vec<_> = waits(&facts, window)
        .into_iter()
        .map(|w| (w.seat.1, w.cause, w.id, w.start_ms, w.end_ms, w.open))
        .collect();
    assert_eq!(
        got,
        vec![(
            "feature".to_owned(),
            Some(WaitCause::HumanReview),
            "work item w".to_owned(),
            120,
            160,
            false
        )]
    );
    let mut o = String::new();
    render_waits(&mut o, &facts, window);
    assert!(
        o.contains("\n  work item spans with no recorded stage or HITL flag: 1 (left out of human review)\n"),
        "{o}"
    );
}

/// Blocked, stale and unresponsive are evidence that work stopped, listed apart from the waits.
/// Blocked work with an open request, or a quiet item whose owner has an open wait, is
/// explained and not listed. The blocked text is never read.
#[test]
fn progress_lists_what_stopped_with_nothing_recorded_to_explain_it() {
    let mut unread = delivery("lead", 6, 140);
    unread.offered = Some(at("a", 141));
    let facts = Facts {
        seats: vec![
            seat("feature", "feature_lead", "claude"),
            seat("other", "feature_lead", "claude"),
            seat("lead", "repo_lead", "codex"),
        ],
        deliveries: vec![unread, delivery("lead", 7, 190)],
        requests: vec![RequestFact {
            context: "t".into(),
            request: "q1".into(),
            callback: "other".into(),
            owner_is_user: true,
            owner_member: None,
            created_wall_ms: 150,
            answered_wall_ms: None,
            resolved_wall_ms: None,
            withdrawn: false,
            withdrawn_wall_ms: None,
        }],
        wakes: vec![
            WakeFact {
                context: "t".into(),
                member: "lead".into(),
                kind: "codex_queue".into(),
                failure: Some("timeout".into()),
                reported_wall_ms: 142,
                attempt_wall_ms: 142,
            },
            WakeFact {
                context: "t".into(),
                member: "feature".into(),
                kind: "claude_mod".into(),
                failure: Some("timeout".into()),
                reported_wall_ms: 143,
                attempt_wall_ms: 143,
            },
        ],
        work_items: vec![
            // Blocked since 120, no request: listed.
            work_item(
                "feature",
                "a",
                vec![
                    registered(100),
                    revision(
                        120,
                        &["blocked_operation"],
                        Some("implementing"),
                        Some(false),
                        Some(true),
                    ),
                ],
            ),
            // Blocked with an open request to the user: explained.
            work_item(
                "other",
                "b",
                vec![
                    registered(100),
                    revision(
                        120,
                        &["blocked_operation"],
                        Some("implementing"),
                        Some(false),
                        Some(true),
                    ),
                ],
            ),
            // Quiet since 110 with nothing open for its owner: stale.
            work_item(
                "feature",
                "c",
                vec![
                    registered(100),
                    revision(
                        110,
                        &["stage"],
                        Some("implementing"),
                        Some(false),
                        Some(false),
                    ),
                ],
            ),
            // Quiet, but its owner has an undelivered item: explained.
            work_item(
                "lead",
                "d",
                vec![
                    registered(100),
                    revision(
                        110,
                        &["stage"],
                        Some("implementing"),
                        Some(false),
                        Some(false),
                    ),
                ],
            ),
            // Recently revised: not stale.
            work_item(
                "feature",
                "e",
                vec![
                    registered(100),
                    revision(
                        180,
                        &["stage"],
                        Some("implementing"),
                        Some(false),
                        Some(false),
                    ),
                ],
            ),
            // Merged: done, not stale.
            work_item(
                "feature",
                "f",
                vec![
                    registered(100),
                    revision(110, &["stage"], Some("merged"), Some(false), Some(false)),
                ],
            ),
            // Its state at until is not in any record.
            work_item(
                "feature",
                "g",
                vec![
                    registered(100),
                    revision(110, &["stage"], None, None, None),
                    revision(250, &["stage"], Some("merged"), Some(false), Some(false)),
                ],
            ),
        ],
        ..Facts::default()
    };
    let mut o = String::new();
    render_progress(
        &mut o,
        &facts,
        Window {
            from_ms: 100,
            until_ms: 200,
        },
        STALE,
    );
    assert_eq!(
        o,
        "
Progress (evidence, not waits; listed after 30 ms)
  receipt to first CBC activity, actionable items: n=0 no activity by until=0 estimates=0
  unresponsive seats (an actionable item unreceipted): 1 [t/lead: items=1 oldest=60 ms wake attempts since: accepted=0 failed=1]
  blocked_operation set, no open request: 1 [t/feature work item a, blocked for 80 ms]
  quiet work items, no open wait explains it (cause unknown): 1 [t/feature work item c, no revision for 90 ms]
  work items with no recorded state at until: 1 (left out)
"
    );
}

fn flags(item: &WorkItemFact) -> Vec<(Option<bool>, Option<bool>)> {
    item.revisions
        .iter()
        .map(|r| (r.state.hitl, r.state.blocked))
        .collect()
}

/// HITL is written only when it differs, so a revision that names it flipped it. A revision that
/// names `blocked_operation` set it if it was unset, and it was set before if it ends unset; a
/// change from set to set may be new text, so it stays unknown.
#[test]
fn flags_are_replayed_from_the_fields_each_revision_changed() {
    // No report room: no event gives HITL between registration and the end state.
    let review = work_item(
        "feature",
        "w",
        vec![
            registered(100),
            revision(110, &["stage"], None, None, None),
            revision(120, &["hitl"], None, None, None),
            revision(
                130,
                &["hitl"],
                Some("ready_to_merge"),
                Some(false),
                Some(false),
            ),
        ],
    );
    assert_eq!(
        flags(&review),
        vec![
            (Some(false), Some(false)),
            (Some(false), Some(false)),
            (Some(true), Some(false)),
            (Some(false), Some(false)),
        ]
    );
    let facts = Facts {
        seats: vec![seat("feature", "feature_lead", "claude")],
        work_items: vec![review],
        ..Facts::default()
    };
    let got: Vec<_> = waits(
        &facts,
        Window {
            from_ms: 100,
            until_ms: 200,
        },
    )
    .into_iter()
    .map(|w| (w.cause, w.start_ms, w.end_ms))
    .collect();
    assert_eq!(got, vec![(Some(WaitCause::HumanReview), 120, 130)]);

    let blocked = work_item(
        "feature",
        "b",
        vec![
            registered(100),
            revision(110, &["blocked_operation"], None, None, None),
            revision(120, &["blocked_operation"], None, None, None),
            revision(
                130,
                &["stage"],
                Some("implementing"),
                Some(false),
                Some(false),
            ),
        ],
    );
    assert_eq!(
        flags(&blocked),
        vec![
            (Some(false), Some(false)),
            (Some(false), Some(true)),
            (Some(false), Some(false)),
            (Some(false), Some(false)),
        ]
    );
    let reworded = work_item(
        "feature",
        "r",
        vec![
            registered(100),
            revision(110, &["blocked_operation"], None, None, None),
            revision(120, &["blocked_operation"], None, None, None),
            revision(
                130,
                &["blocked_operation"],
                Some("planning"),
                Some(false),
                Some(true),
            ),
        ],
    );
    assert_eq!(
        flags(&reworded),
        vec![
            (Some(false), Some(false)),
            (Some(false), Some(true)),
            (Some(false), None),
            (Some(false), Some(true)),
        ]
    );

    // Blocked since 110, unblocked before it: exact. After an unknown revision: a lower bound.
    let facts = Facts {
        seats: vec![seat("feature", "feature_lead", "claude")],
        work_items: vec![blocked, reworded],
        ..Facts::default()
    };
    let mut o = String::new();
    render_progress(
        &mut o,
        &facts,
        Window {
            from_ms: 100,
            until_ms: 115,
        },
        STALE,
    );
    assert!(
        o.contains("no open request: 2 [t/feature work item b, blocked for 5 ms; t/feature work item r, blocked for 5 ms]"),
        "{o}"
    );
    let mut o = String::new();
    render_progress(
        &mut o,
        &facts,
        Window {
            from_ms: 100,
            until_ms: 150,
        },
        STALE,
    );
    assert!(
        o.contains("no open request: 1 [t/feature work item r, blocked for at least 20 ms]"),
        "{o}"
    );
}

fn request(callback: &str, id: &str, created: i64) -> RequestFact {
    RequestFact {
        context: "t".into(),
        request: id.into(),
        callback: callback.into(),
        owner_is_user: true,
        owner_member: None,
        created_wall_ms: created,
        answered_wall_ms: None,
        resolved_wall_ms: None,
        withdrawn: false,
        withdrawn_wall_ms: None,
    }
}

fn wake(member: &str, failure: Option<&str>, attempt: i64, reported: i64) -> WakeFact {
    WakeFact {
        context: "t".into(),
        member: member.into(),
        kind: "codex_queue".into(),
        failure: failure.map(str::to_owned),
        reported_wall_ms: reported,
        attempt_wall_ms: attempt,
    }
}

fn blocked_item(owner: &str, item: &str) -> WorkItemFact {
    work_item(
        owner,
        item,
        vec![
            registered(100),
            revision(
                120,
                &["blocked_operation"],
                Some("implementing"),
                Some(false),
                Some(true),
            ),
        ],
    )
}

/// What the Progress lines take from each record: wakes by when they were attempted, samples by
/// when the item was receipted, a request open until the owner answers it (a relay leaves it
/// open; a withdrawal no record dates may not have happened yet), and a retired seat is gone.
#[test]
fn progress_reads_each_fact_at_the_time_it_happened() {
    let mut early = delivery("feature", 8, 90);
    early.receipted = Some(at("a", 110));
    early.active = Some(at("a", 130));
    let mut relayed = request("feature", "q1", 105);
    relayed.answered_wall_ms = Some(150);
    let mut withdrawn = request("other", "q2", 105);
    withdrawn.withdrawn = true;
    let facts = Facts {
        seats: vec![
            seat("feature", "feature_lead", "claude"),
            seat("other", "feature_lead", "claude"),
            seat("lead", "repo_lead", "codex"),
            seat("gone", "feature_lead", "claude"),
        ],
        deliveries: vec![early, delivery("gone", 5, 110), delivery("lead", 6, 140)],
        requests: vec![relayed, withdrawn],
        wakes: vec![
            // Attempted before the item, reported after it: not a wake since.
            wake("lead", Some("timeout"), 130, 145),
            // Attempted by until, reported after it: a wake since.
            wake("lead", None, 150, 210),
        ],
        identity: vec![IdentityFact {
            context: "t".into(),
            member: "gone".into(),
            kind: "retired".into(),
            epoch: 1,
            at_wall_ms: 160,
        }],
        work_items: vec![blocked_item("feature", "a"), blocked_item("other", "b")],
        ..Facts::default()
    };
    let progress = |until_ms| {
        let mut o = String::new();
        render_progress(
            &mut o,
            &facts,
            Window {
                from_ms: 100,
                until_ms,
            },
            STALE,
        );
        o
    };
    let o = progress(200);
    assert!(
        o.contains("actionable items: n=1 median=20 "),
        "committed before the window, receipted in it: {o}"
    );
    assert!(
        o.contains(
            "unreceipted): 1 [t/lead: items=1 oldest=60 ms wake attempts since: accepted=1 failed=0]"
        ),
        "{o}"
    );
    assert!(o.contains("no open request: 0\n"), "{o}");
    let o = progress(150);
    assert!(
        o.contains("unreceipted): 1 [t/gone: items=1 oldest=40 ms"),
        "retired after until: {o}"
    );
}

/// A withdrawal no record dates may not have happened by `until`: its request may still explain
/// an owner's quiet item, so the item is not listed as quiet.
#[test]
fn an_undated_withdrawal_may_still_explain_quiet_work() {
    let mut withdrawn = request("feature", "q1", 105);
    withdrawn.withdrawn = true;
    let quiet = work_item(
        "feature",
        "c",
        vec![
            registered(100),
            revision(
                110,
                &["stage"],
                Some("implementing"),
                Some(false),
                Some(false),
            ),
        ],
    );
    let facts = Facts {
        seats: vec![seat("feature", "feature_lead", "claude")],
        requests: vec![withdrawn],
        work_items: vec![quiet],
        ..Facts::default()
    };
    let mut o = String::new();
    render_progress(
        &mut o,
        &facts,
        Window {
            from_ms: 100,
            until_ms: 200,
        },
        STALE,
    );
    assert!(o.contains("(cause unknown): 0\n"), "{o}");
}

/// The end state alone gives a stage, and it reaches back across every revision that left the
/// stage alone.
#[test]
fn a_known_value_reaches_back_across_a_long_history() {
    let mut revisions = vec![registered(100), revision(101, &["stage"], None, None, None)];
    revisions.extend((2..2000).map(|i| revision(100 + i, &["summary"], None, None, None)));
    revisions.push(revision(
        3000,
        &["summary"],
        Some("in_review"),
        Some(false),
        Some(false),
    ));
    let item = work_item("feature", "long", revisions);
    assert!(item.revisions[1..]
        .iter()
        .all(|r| r.state.stage.as_deref() == Some("in_review")));
}
