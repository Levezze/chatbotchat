use super::*;

fn at(instance: &str, ms: i64) -> Stamp {
    Stamp {
        instance: instance.into(),
        mono_us: ms * 1000,
        wall_ms: ms,
    }
}

fn seat(member: &str, role: &str, host: &str) -> Seat {
    Seat {
        context: "t".into(),
        member: member.into(),
        role: role.into(),
        active: true,
        retired: false,
        epoch: 1,
        session: Some(format!("{member}-native")),
        host: Some(host.into()),
    }
}

fn binding(member: &str, epoch: i64, host: &str, profile: &str, from: i64) -> BindingFact {
    BindingFact {
        context: "t".into(),
        member: member.into(),
        epoch,
        host: Some(host.into()),
        profile: Some(profile.into()),
        from_wall_ms: from,
    }
}

fn delivery(member: &str, sequence: i64, committed: i64) -> Delivery {
    Delivery {
        context: "t".into(),
        member: member.into(),
        sequence,
        actionable: true,
        committed: at("a", committed),
        offered: None,
        receipted: None,
        woken: None,
        active: None,
        superseded: Superseded::Not,
    }
}

#[test]
fn nearest_rank_distribution() {
    assert_eq!(distribution(&[]), "n=0");
    assert_eq!(distribution(&[7]), "n=1 median=7 p90=7 max=7");
    // ranks: p50 -> ceil(5)=5th, p90 -> ceil(9)=9th
    let ten: Vec<i64> = (1..=10).rev().collect();
    assert_eq!(distribution(&ten), "n=10 median=5 p90=9 max=10");
    // p50 of 3 -> ceil(1.5)=2nd; p90 -> ceil(2.7)=3rd
    assert_eq!(distribution(&[30, 10, 20]), "n=3 median=20 p90=30 max=30");
}

#[test]
fn union_merges_overlaps_and_touching_spans() {
    assert_eq!(union_length(&[]), 0);
    assert_eq!(union_length(&[(0, 10), (5, 15), (15, 20), (30, 31)]), 21);
}

#[test]
fn clipping_keeps_only_the_window() {
    let w = Window {
        from_ms: 100,
        until_ms: 200,
    };
    assert_eq!(clip(w, 50, Some(90)), None, "ended before the window");
    assert_eq!(clip(w, 201, None), None, "started after until");
    assert_eq!(clip(w, 50, Some(150)), Some((100, 150, false)));
    assert_eq!(
        clip(w, 150, Some(250)),
        Some((150, 200, true)),
        "closes after until"
    );
    assert_eq!(clip(w, 150, None), Some((150, 200, true)));
    assert_eq!(clip(w, 200, Some(200)), Some((200, 200, false)));
}

/// State at `until` comes from timestamps: an answer after `until` leaves the request open, and
/// a receipt after `until` leaves the item pending. A receipt opens no wait: what the member does
/// next (coding, or nothing) is not in the records.
#[test]
fn waits_take_state_at_until_from_timestamps() {
    let mut d = delivery("feature", 5, 120);
    d.offered = Some(at("a", 125));
    d.receipted = Some(at("a", 180));
    d.active = Some(at("a", 190));
    let facts = Facts {
        seats: vec![
            seat("lead", "repo_lead", "codex"),
            seat("feature", "feature_lead", "claude"),
        ],
        deliveries: vec![d],
        requests: vec![RequestFact {
            context: "t".into(),
            request: "q1".into(),
            callback: "feature".into(),
            owner_is_user: false,
            owner_member: Some("lead".into()),
            created_wall_ms: 110,
            answered_wall_ms: Some(170),
            resolved_wall_ms: Some(170),
            withdrawn: false,
            withdrawn_wall_ms: None,
        }],
        ..Facts::default()
    };
    let early = waits(
        &facts,
        Window {
            from_ms: 100,
            until_ms: 160,
        },
    );
    assert_eq!(
        early,
        vec![
            WaitInterval {
                seat: ("t".into(), "feature".into()),
                cause: Some(WaitCause::Primarch),
                id: "request q1".into(),
                start_ms: 110,
                end_ms: 160,
                open: true,
            },
            WaitInterval {
                seat: ("t".into(), "feature".into()),
                cause: Some(WaitCause::Delivery),
                id: "item 5".into(),
                start_ms: 120,
                end_ms: 160,
                open: true,
            },
        ]
    );
    let late = waits(
        &facts,
        Window {
            from_ms: 100,
            until_ms: 200,
        },
    );
    let causes: Vec<_> = late
        .iter()
        .map(|w| (w.cause, w.duration(), w.open))
        .collect();
    assert_eq!(
        causes,
        vec![
            (Some(WaitCause::Primarch), 60, false),
            (Some(WaitCause::Delivery), 60, false),
        ]
    );
}

#[test]
fn a_request_to_an_unclassified_owner_is_unknown_and_the_user_is_known() {
    let mut facts = Facts {
        seats: vec![seat("helper", "participant", "claude")],
        ..Facts::default()
    };
    for (id, owner) in [("a", Some("helper")), ("b", None)] {
        facts.requests.push(RequestFact {
            context: "t".into(),
            request: id.into(),
            callback: "x".into(),
            owner_is_user: owner.is_none(),
            owner_member: owner.map(str::to_owned),
            created_wall_ms: 0,
            answered_wall_ms: None,
            resolved_wall_ms: None,
            withdrawn: true,
            withdrawn_wall_ms: Some(5),
        });
    }
    let w = waits(
        &facts,
        Window {
            from_ms: 0,
            until_ms: 10,
        },
    );
    assert_eq!(w[0].cause, None);
    assert_eq!(w[1].cause, Some(WaitCause::User));
    assert!(w.iter().all(|w| w.end_ms == 5 && !w.open));
}

/// Mono time within one instance; wall time across instances, counted as an estimate.
#[test]
fn latency_prefers_monotonic_time() {
    let same = Stamp {
        instance: "a".into(),
        mono_us: 1_500,
        wall_ms: 999_999,
    };
    assert_eq!(at("a", 1).until(&same), (0, false));
    assert_eq!(at("a", 1).until(&at("b", 41)), (40, true));
}

const STALE: i64 = 30;

fn header() -> Header {
    Header {
        trial: 1,
        build_commit: "abc".into(),
        manifest_name: "trial-1.json".into(),
        manifest_sha256: "m".into(),
        baseline_name: "snapshot-100-x.sqlite3".into(),
        baseline_sha256: "b".into(),
        end_name: "snapshot-200-y.sqlite3".into(),
        end_sha256: "e".into(),
    }
}

/// The whole template, byte for byte, from hand-built facts.
#[test]
fn the_report_is_the_section_8_template_in_order() {
    let mut first = delivery("feature", 5, 120);
    first.offered = Some(at("a", 125));
    first.receipted = Some(at("a", 130));
    first.woken = Some(at("a", 128));
    first.active = Some(at("b", 150));
    let mut second = delivery("lead", 6, 140);
    second.offered = Some(at("a", 141));
    let third = delivery("lead", 7, 150);
    let facts = Facts {
        seats: vec![
            seat("feature", "feature_lead", "claude"),
            seat("lead", "repo_lead", "codex"),
        ],
        bindings: vec![
            binding("feature", 1, "claude", "desktop", i64::MIN),
            binding("lead", 1, "codex", "cli", i64::MIN),
        ],
        deliveries: vec![first, second, third],
        wakes: vec![
            WakeFact {
                context: "t".into(),
                member: "feature".into(),
                kind: "claude_channel".into(),
                failure: None,
                reported_wall_ms: 128,
                attempt_wall_ms: 128,
            },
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
                member: "lead".into(),
                kind: "codex_queue".into(),
                failure: None,
                reported_wall_ms: 999,
                attempt_wall_ms: 999,
            },
        ],
        identity: vec![IdentityFact {
            context: "t".into(),
            member: "feature".into(),
            kind: "rebound".into(),
            epoch: 2,
            at_wall_ms: 160,
        }],
        connections: vec![
            ConnectionFact {
                context: "t".into(),
                first: "feature".into(),
                second: "lead".into(),
                room: "r1".into(),
                supersedes: None,
                introduced_wall_ms: Some(101),
            },
            ConnectionFact {
                context: "t".into(),
                first: "lead".into(),
                second: "feature".into(),
                room: "r2".into(),
                supersedes: None,
                introduced_wall_ms: Some(102),
            },
            ConnectionFact {
                context: "t".into(),
                first: "feature".into(),
                second: "lead".into(),
                room: "r3".into(),
                supersedes: Some("r1".into()),
                introduced_wall_ms: Some(103),
            },
        ],
        sent: vec![SentFact {
            context: "t".into(),
            sender: "lead".into(),
            wall_ms: 150,
        }],
        merges: vec![170, 250],
        work_items: vec![work_item(
            "feature",
            "w",
            vec![
                registered(105),
                revision(110, &["stage"], Some("ready_to_merge"), Some(false), None),
                revision(
                    115,
                    &["hitl"],
                    Some("ready_to_merge"),
                    Some(true),
                    Some(false),
                ),
            ],
        )],
        ..Facts::default()
    };
    let tally = Tally::parse(
        "tally.json",
        br#"{"t":{"feature":{"cbc":0,"native_setup":2}}}"#,
        &facts.seats,
    )
    .unwrap();
    let window = Window {
        from_ms: 100,
        until_ms: 200,
    };
    let text = render(&header(), &facts, Some(&tally), &[], window, STALE);
    let expected = format!(
        "Trial 1 — build abc — result: missing (recorded by the trial manager)
Window: 100 .. 200 wall ms (100 ms)
Manifest: trial-1.json, sha256 m
Baseline snapshot: snapshot-100-x.sqlite3, sha256 b (verified against the manifest)
End snapshot: snapshot-200-y.sqlite3, sha256 e
Tally: tally.json, sha256 {tally_sha}
Samples: missing (no sampler file given)

Phase 1: missing (judged by the trial manager against protocol section 4)

Waits (wall time, clipped to the window)
  t/feature — waiting on human review, by policy: count=1 open=1 sum=85 ms n=1 median=85 p90=85 max=85 share=85.0%
  t/feature — waiting on delivery: count=1 open=0 sum=10 ms n=1 median=10 p90=10 max=10 share=10.0%
  t/lead — waiting on delivery: count=2 open=2 sum=110 ms n=2 median=50 p90=60 max=60 share=60.0%
  waiting on human review, by policy: partial — PR observations: the wait runs from the member's own ready_to_merge with HITL on, not from a PR check
  waiting on the Primarch: partial — holds (#114); open requests to the Primarch are derived
  waiting on a resource: missing (holds on named resources (#114))
  waiting on CI: missing (PR observations with check state on the current head)
  ready but idle: missing (host turn facts: whether the host was idle or mid-turn after a receipt)
  Ten longest:
    85 ms — t/feature — waiting on human review, by policy — work item w — +15 ms .. +100 ms (open at until)
    60 ms — t/lead — waiting on delivery — item 6 — +40 ms .. +100 ms (open at until)
    50 ms — t/lead — waiting on delivery — item 7 — +50 ms .. +100 ms (open at until)
    10 ms — t/feature — waiting on delivery — item 5 — +20 ms .. +30 ms

Progress (evidence, not waits; listed after 30 ms)
  receipt to first CBC activity, actionable items: n=1 median=20 p90=20 max=20 no activity by until=0 estimates=1
  unresponsive seats (an actionable item unreceipted): 1 [t/lead: items=2 oldest=60 ms wake attempts since: accepted=0 failed=1]
  blocked_operation set, no open request: 0
  quiet work items, no open wait explains it (cause unknown): 0

Approval prompts (per session × kind)
  t/feature: cbc=0 native_setup=2 native_refusal=missing (not in the tally) other=missing (not in the tally)
  t/lead: cbc=missing (not in the tally) native_setup=missing (not in the tally) native_refusal=missing (not in the tally) other=missing (not in the tally)

Delivery (expected recipients of items committed in the window)
  committed=3 receipted=1 superseded=0 failed=missing (no delivery-failure record)
  pending at until: never offered=1 offered, not receipted=1
  wake attempts claude_channel: accepted=1 failed=[]
  wake attempts codex_queue: accepted=0 failed=[timeout=1]

Wake latency (monotonic within a core instance; across instances wall time, counted as estimates)
  claude/desktop commit to wake accepted: n=1 median=8 p90=8 max=8 missing=0 estimates=0
  claude/desktop commit to first activity: n=1 median=30 p90=30 max=30 missing=0 estimates=1
  codex/cli commit to wake accepted: n=0 missing=2 estimates=0
  codex/cli commit to first activity: n=0 missing=2 estimates=0

Autonomy
  merges recorded on work items: 1 (from work events; an item with no report room is not seen)
  merges without a Primarch yes: missing (needs PR observations and message classification)
  routine permission messages: missing (needs PR observations and message classification)
  go-ahead requests: missing (needs PR observations and message classification)

Rooms and identity
  duplicate peer rooms: 1 [t/feature+lead: 2 rooms]
  identity changes (rebinds): 1 [t/feature epoch 2 at +60 ms]
  enrolled in the window: 0
  retired in the window: 0
  legacy skills loaded: missing (the core does not see skills)

Primarch
  interventions by kind: missing (no intervention record)
  turns per hour: missing (the core sees CBC items, not turns)
  t/lead: 1 CBC items sent in 0.000 h

Cost: missing (no sampler file given)

Outcome: missing (written by the trial manager)

Findings: missing (written by the trial manager)

Changes for the next trial: missing (written by the trial manager)
",
        tally_sha = tally.sha256
    );
    assert_eq!(text, expected);
    assert_eq!(
        render(&header(), &facts, Some(&tally), &[], window, STALE),
        text
    );
}

#[test]
fn only_a_stage_change_to_merged_is_a_merge() {
    let event = |changed: &str, stage: &str| {
        format!(
            r#"{{"item":"w","revision":4,"actor":"m","changed":{changed},"stage":"{stage}","hitl":false}}"#
        )
    };
    assert_eq!(merge_revision(&event(r#"["stage"]"#, "merged")), Some(4));
    assert_eq!(merge_revision(&event(r#"["next_action"]"#, "merged")), None);
    assert_eq!(merge_revision(&event(r#"["stage"]"#, "in_review")), None);
    assert_eq!(merge_revision("not json"), None);
}

#[test]
fn a_tally_must_name_known_seats_and_kinds() {
    let seats = [seat("lead", "repo_lead", "codex")];
    assert!(Tally::parse("x", br#"{"t":{"ghost":{"cbc":1}}}"#, &seats).is_err());
    assert!(Tally::parse("x", br#"{"t":{"lead":{"clicks":1}}}"#, &seats).is_err());
    assert!(Tally::parse("x", br#"{"t":{"lead":{"cbc":-1}}}"#, &seats).is_err());
    assert!(Tally::parse("x", br#"{"t/lead":{"cbc":3}}"#, &seats).is_err());
    assert!(Tally::parse("x", br#"{"t":{"lead":{"cbc":3}}}"#, &seats).is_ok());
}

/// A delivery belongs to the binding in force when its item was committed, not to whatever
/// the seat is bound to in the end snapshot; a seat with no binding then is `unknown`.
#[test]
fn latency_groups_by_the_binding_in_force_at_commit() {
    let mut before = delivery("feature", 5, 120);
    before.woken = Some(at("a", 125));
    let mut after = delivery("feature", 6, 160);
    after.woken = Some(at("a", 162));
    let late = delivery("feature", 8, 180);
    let facts = Facts {
        seats: vec![seat("feature", "feature_lead", "codex")],
        bindings: vec![
            binding("feature", 1, "claude", "desktop", i64::MIN),
            binding("feature", 2, "codex", "cli", 150),
            // Rebound without a target at 165: the cli target no longer holds.
            BindingFact {
                profile: None,
                epoch: 3,
                from_wall_ms: 165,
                ..binding("feature", 3, "codex", "", 0)
            },
        ],
        deliveries: vec![before, after, late, delivery("ghost", 7, 170)],
        ..Facts::default()
    };
    let mut o = String::new();
    render_latency(
        &mut o,
        &facts,
        Window {
            from_ms: 100,
            until_ms: 200,
        },
    );
    assert_eq!(
        o,
        "
Wake latency (monotonic within a core instance; across instances wall time, counted as estimates)
  claude/desktop commit to wake accepted: n=1 median=5 p90=5 max=5 missing=0 estimates=0
  claude/desktop commit to first activity: n=0 missing=1 estimates=0
  codex/cli commit to wake accepted: n=1 median=2 p90=2 max=2 missing=0 estimates=0
  codex/cli commit to first activity: n=0 missing=1 estimates=0
  codex/unknown commit to wake accepted: n=0 missing=1 estimates=0
  codex/unknown commit to first activity: n=0 missing=1 estimates=0
  unknown commit to wake accepted: n=0 missing=1 estimates=0
  unknown commit to first activity: n=0 missing=1 estimates=0
"
    );
}

/// IDs may contain `/`, so two seats can print alike: they are grouped by (context, member)
/// and printed quoted.
#[test]
fn seats_that_would_print_alike_stay_apart_and_are_quoted() {
    let one = Delivery {
        context: "a".into(),
        member: "b/c".into(),
        ..delivery("x", 1, 110)
    };
    let two = Delivery {
        context: "a/b".into(),
        member: "c".into(),
        ..delivery("x", 2, 120)
    };
    let facts = Facts {
        deliveries: vec![one, two],
        ..Facts::default()
    };
    let mut o = String::new();
    render_waits(
        &mut o,
        &facts,
        Window {
            from_ms: 100,
            until_ms: 200,
        },
    );
    assert!(
        o.contains("\n  \"a\"/\"b/c\" — waiting on delivery: count=1 open=1 sum=90 ms "),
        "{o}"
    );
    assert!(
        o.contains("\n  \"a/b\"/\"c\" — waiting on delivery: count=1 open=1 sum=80 ms "),
        "{o}"
    );
    assert_eq!(seat_label("t", "lead"), "t/lead");
}

/// A withdrawal from before withdrawal times were recorded cannot be placed in time: it is
/// left out of the waits and counted, never guessed.
#[test]
fn a_withdrawal_with_no_recorded_time_is_counted_not_guessed() {
    let facts = Facts {
        requests: vec![RequestFact {
            context: "t".into(),
            request: "q1".into(),
            callback: "feature".into(),
            owner_is_user: true,
            owner_member: None,
            created_wall_ms: 110,
            answered_wall_ms: None,
            resolved_wall_ms: None,
            withdrawn: true,
            withdrawn_wall_ms: None,
        }],
        ..Facts::default()
    };
    let window = Window {
        from_ms: 100,
        until_ms: 200,
    };
    assert_eq!(waits(&facts, window), vec![]);
    let mut o = String::new();
    render_waits(&mut o, &facts, window);
    assert!(
        o.contains("\n  requests withdrawn with no recorded time: 1 (left out)\n"),
        "{o}"
    );

    // Answered before it was withdrawn: the answer ends the wait, so it is kept and not
    // counted as undated.
    let mut answered = facts.clone();
    answered.requests[0].answered_wall_ms = Some(150);
    let kept = waits(&answered, window);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(
        (kept[0].start_ms, kept[0].end_ms, kept[0].open),
        (110, 150, false)
    );
    let mut o = String::new();
    render_waits(&mut o, &answered, window);
    assert!(!o.contains("no recorded time"), "{o}");
}

/// Bindings come from enrolments and rebinds, dated by their identity event, with the host and
/// profile of the epoch's native target. A rebind without a target ends the earlier target: its
/// host comes from the invite and its profile is unknown.
#[tokio::test]
async fn bindings_load_with_their_profile_and_the_time_they_took_effect() {
    let temp = tempfile::tempdir().unwrap();
    let sandbox = Sandbox::initialize(
        &temp.path().join("candidate"),
        8990,
        &[temp.path().join("daily/state.db")],
    )
    .unwrap();
    let owner = crate::owner::OwnerControl::open(&sandbox).unwrap();
    let store = crate::store::Store::open(&sandbox).await.unwrap();
    let target = |repository: &str| {
        serde_json::json!({"v":1,"profile":"unknown","repository":repository,"worktree":null,
            "cwd":format!("/fixtures/{repository}"),"saved_project":{"status":"not_exposed"},
            "saved_environment":{"status":"not_exposed"},
            "placement":{"evidence_ref":"synthetic-ui-observation"}})
    };
    let spec = serde_json::from_value(serde_json::json!({
        "context":"demo", "device":"laptop", "members":[
            {"member":"api","role":"repo_lead","host":"codex","session":"codex-native",
             "evidence_ref":"read-1","repository":"api","label":"api","summary":"test",
             "target":target("api")},
            {"member":"client","role":"feature_lead","host":"claude","session":"claude-native",
             "evidence_ref":"hook-2","repository":"client","label":"client","summary":"test",
             "target":target("client")}
        ], "grants":[]
    }))
    .unwrap();
    let before = crate::facts::wall_ms();
    owner.provision(&store, spec).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let rebound_after = crate::facts::wall_ms();
    let proof = crate::enrollment::SessionEvidence::from_trusted_adapter(
        crate::enrollment::NativeHost::Codex,
        "laptop",
        "codex-native-2",
        "read-3",
    )
    .unwrap();
    let invite = store
        .issue_enrollment_invite("demo", "client", &proof, 60)
        .await
        .unwrap();
    store
        .consume_enrollment_invite(invite.expose_token_for_adapter(), &proof)
        .await
        .unwrap();
    let snapshot = crate::evidence::take_snapshot(&store, sandbox.root())
        .await
        .unwrap();
    let evidence = Evidence::open(&sandbox, &snapshot.file).await.unwrap();
    let facts = Facts::load(&evidence).await.unwrap();
    evidence.close().await;
    let got: Vec<_> = facts
        .bindings
        .iter()
        .map(|b| {
            (
                b.member.as_str(),
                b.epoch,
                b.host.as_deref(),
                b.profile.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        got,
        vec![
            ("api", 1, Some("codex"), Some("unknown")),
            ("client", 1, Some("claude"), Some("unknown")),
            ("client", 2, Some("codex"), None),
        ]
    );
    assert!(facts
        .bindings
        .iter()
        .all(|b| (before..=snapshot.taken_wall_ms).contains(&b.from_wall_ms)));
    assert!(facts.bindings[2].from_wall_ms >= rebound_after);
}

/// An unread notice is replaced when the newer one arrives. One already offered stays in its batch
/// until receipt; a batch's drop is not dated, so one offered and later dropped is replaced at an
/// unknown time. A receipt, or a batch still holding it at the end, means it was never replaced.
#[test]
fn a_notice_is_superseded_when_replaced_unless_offered_first() {
    let unread = delivery("lead", 4, 110);
    assert_eq!(
        superseded_at(&unread, None, false),
        Superseded::Not,
        "not replaced"
    );
    assert_eq!(
        superseded_at(&unread, Some(130), false),
        Superseded::At(130)
    );

    let offered = Delivery {
        offered: Some(at("a", 120)),
        ..delivery("lead", 4, 110)
    };
    assert_eq!(
        superseded_at(&offered, Some(130), true),
        Superseded::Not,
        "still held in a batch at the end, possibly a later one after a rebind"
    );
    assert_eq!(
        superseded_at(&offered, Some(130), false),
        Superseded::Undated { after: 130 },
        "its batch was dropped unreceipted, at a time no record gives, but not before the newer notice"
    );
    let receipted = Delivery {
        receipted: Some(at("a", 140)),
        ..offered.clone()
    };
    assert_eq!(superseded_at(&receipted, Some(130), false), Superseded::Not);

    // In the report: both were replaced at 130, so both are pending before it. After it the dated
    // one is superseded, and the undated one is left out of pending and the waits and counted on
    // its own: it was dropped at some point after 130, and no record says when.
    // Notices only inform: they are counted as delivered or not, and never waited on.
    let facts = Facts {
        deliveries: vec![
            Delivery {
                superseded: Superseded::At(130),
                actionable: false,
                ..unread
            },
            Delivery {
                superseded: Superseded::Undated { after: 130 },
                actionable: false,
                ..offered
            },
        ],
        ..Facts::default()
    };
    let cut = |until_ms| {
        let window = Window {
            from_ms: 100,
            until_ms,
        };
        let mut o = String::new();
        render_delivery(&mut o, &facts, window);
        let open = waits(&facts, window)
            .iter()
            .filter(|w| w.open && w.cause == Some(WaitCause::Delivery))
            .count();
        (o, open)
    };
    let (early, open) = cut(125);
    assert!(early.contains("receipted=0 superseded=0 "), "{early}");
    assert!(
        early.contains("never offered=1 offered, not receipted=1"),
        "{early}"
    );
    assert!(!early.contains("unknown time"), "{early}");
    assert_eq!(open, 0);
    let (late, open) = cut(200);
    assert!(late.contains("receipted=0 superseded=1 "), "{late}");
    assert!(
        late.contains("never offered=0 offered, not receipted=0"),
        "{late}"
    );
    assert!(
        late.contains("\n  superseded at an unknown time: 1 (offered, then dropped unreceipted; left out of pending and the waits)\n"),
        "{late}"
    );
    assert_eq!(open, 0);
}

#[test]
fn duplicate_peer_rooms_count_every_extra_chain_head() {
    let head = |context: &str, first: &str, second: &str, room: &str| ConnectionFact {
        context: context.into(),
        first: first.into(),
        second: second.into(),
        room: room.into(),
        supersedes: None,
        introduced_wall_ms: Some(101),
    };
    let facts = Facts {
        connections: vec![
            head("t", "feature", "lead", "r1"),
            head("t", "lead", "feature", "r2"),
            head("t", "feature", "lead", "r3"),
            head("t", "other", "lead", "r4"),
            head("t", "lead", "other", "r5"),
        ],
        ..Facts::default()
    };
    let mut o = String::new();
    render_rooms_identity(
        &mut o,
        &facts,
        Window {
            from_ms: 100,
            until_ms: 200,
        },
    );
    assert!(
        o.contains("  duplicate peer rooms: 3 [t/feature+lead: 3 rooms; t/lead+other: 2 rooms]\n"),
        "{o}"
    );
}

fn revision(
    at_wall_ms: i64,
    changed: &[&str],
    stage: Option<&str>,
    hitl: Option<bool>,
    blocked: Option<bool>,
) -> RevisionFact {
    RevisionFact {
        at_wall_ms,
        changed: changed.iter().map(|c| (*c).to_owned()).collect(),
        state: ItemState {
            stage: stage.map(str::to_owned),
            hitl,
            blocked,
        },
    }
}

/// As loaded: a field a revision did not change is carried from its neighbours.
fn work_item(owner: &str, item: &str, mut revisions: Vec<RevisionFact>) -> WorkItemFact {
    fill_states(&mut revisions);
    WorkItemFact {
        context: "t".into(),
        item: item.into(),
        owner: owner.into(),
        revisions,
    }
}

fn registered(at_wall_ms: i64) -> RevisionFact {
    revision(
        at_wall_ms,
        &["registered"],
        Some("planning"),
        Some(false),
        Some(false),
    )
}

/// Actionable deliveries, work item state, human review and the progress evidence.
mod work_items;
