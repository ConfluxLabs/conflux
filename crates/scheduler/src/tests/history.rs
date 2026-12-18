use super::*;

fn recorded() -> (View, Agent) {
    let (a, _, task) = fixtures();
    let mut v = View::default();
    v.agents.insert(a.id(), a.clone());
    v.tasks.insert(task.id.clone(), task.clone());
    let attempt = Attempt {
        basis: digest(&v.spec),
        id: "a".into(),
        task: task.id.clone(),
        agent: a.id(),
        score: 100,
        until: 40,
        round: 0,
        started: true,
        epoch: v.epoch,
        updated: 10,
        contributors: Default::default(),
        checkpoint: None,
        artifact: None,
        suspended: false,
        failure: None,
        result: Some("c".into()),
        usage: Usage {
            input: 41,
            output: 7,
            ..Default::default()
        },
    };
    let candidate = Candidate {
        id: "c".into(),
        attempt: attempt.id.clone(),
        task: task.id,
        round: 0,
        spec: digest(&v.spec),
        epoch: v.epoch,
        artifact: "b".repeat(64),
        changes: Default::default(),
        authors: [a.id()].into(),
        risk: Risk::Routine,
        created: 13,
        checks: vec![Finding {
            check: "test".into(),
            passed: false,
            proof: "d".repeat(64),
        }],
        validator: Some("validator".into()),
        weights: Map::new(),
        reviews: Map::new(),
        visual: None,
        permit: false,
        staged: Map::new(),
        receipts: Vec::new(),
        adopted: Vec::new(),
        published: false,
        reopened: false,
        rebased_from: None,
        invalidated_by: None,
    };
    v.attempts.insert(attempt.id.clone(), attempt);
    v.candidates.insert(candidate.id.clone(), candidate);
    (v, a)
}

fn vote(blocking: bool) -> Vote {
    Vote {
        reviewer: "reviewer".into(),
        family: "B".into(),
        weight: 1000,
        approve: false,
        blocking,
        evidence: "Rejected with recorded evidence".into(),
        visual: false,
        reruns: vec![],
    }
}

#[test]
fn changing_the_project_does_not_erase_a_measured_failure() {
    let (mut v, a) = recorded();
    assert_eq!(v.candidates["c"].gate(v.epoch, &v.spec), Gate::Failed);
    assert_eq!(experience(&v, &a, None).personal.rejected, 1);
    v.spec.vision.push_str("A new direction");
    assert_eq!(v.candidates["c"].gate(v.epoch, &v.spec), Gate::Stale);
    let s = experience(&v, &a, Some("rust")).personal;
    assert_eq!((s.attempts, s.rejected, s.tokens), (1, 1, 48));
    assert_eq!(experience(&v, &a, Some("writing")).personal.attempts, 0);
    // No stale proof is a gate on new work.
    assert_eq!(failures(&v, &v.tasks["t"]), 0);
    v.candidates.get_mut("c").unwrap().checks[0].passed = true;
    assert_eq!(experience(&v, &a, None).personal.attempts, 0);
}

#[test]
fn only_conclusive_rejections_survive_policy_changes() {
    let (mut v, a) = recorded();
    let c = v.candidates.get_mut("c").unwrap();
    c.checks[0].passed = true;
    c.reviews.insert("reviewer".into(), vote(false));
    v.epoch += 1;
    assert_eq!(experience(&v, &a, None).personal.attempts, 0);
    v.candidates
        .get_mut("c")
        .unwrap()
        .reviews
        .insert("reviewer".into(), vote(true));
    assert_eq!(experience(&v, &a, None).personal.rejected, 1);
    let mut colleague = a.clone();
    colleague.node = "c".repeat(64);
    assert_eq!(experience(&v, &colleague, None).version.rejected, 1);
    colleague.model = "another".into();
    assert_eq!(experience(&v, &colleague, None).family.rejected, 1);
}

#[test]
fn earlier_peer_clocks_are_not_a_failed_first_attempt() {
    let (mut v, a) = recorded();
    let c = v.candidates.get_mut("c").unwrap();
    c.checks[0].passed = true;
    let mut other = c.clone();
    other.created -= 4;
    other.id = "parallel".into();
    other.attempt = "earlier".into();
    c.published = true;
    let mut peer_attempt = v.attempts["a"].clone();
    peer_attempt.id = other.attempt.clone();
    peer_attempt.result = Some(other.id.clone());
    v.attempts.insert(peer_attempt.id.clone(), peer_attempt);
    v.candidates.insert(other.id.clone(), other);
    let s = experience(&v, &a, None).personal;
    assert_eq!((s.attempts, s.accepted, s.first_pass), (1, 1, 1));
    v.candidates.get_mut("parallel").unwrap().checks[0].passed = false;
    let s = experience(&v, &a, None).personal;
    assert_eq!((s.attempts, s.accepted, s.first_pass), (2, 1, 0));
}

#[test]
fn delayed_regression_recomputes_review_records_and_prediction() {
    let (mut v, a) = recorded();
    let mut reviewer = a.clone();
    reviewer.node = "d".repeat(64);
    v.agents.insert(reviewer.id(), reviewer.clone());
    let c = v.candidates.get_mut("c").unwrap();
    c.checks[0].passed = true;
    c.published = true;
    c.reviews.insert(
        reviewer.id(),
        Vote {
            reviewer: reviewer.id(),
            approve: true,
            ..vote(false)
        },
    );
    let prior = experience(&v, &a, None);
    assert_eq!((prior.version.reviews, prior.version.accurate), (1, 1));
    assert_eq!(experience(&v, &reviewer, None).personal.accurate, 1);
    let (_, cap, t) = fixtures();
    let before = score(&v, &t, &a, &cap, 100, 0).unwrap();
    v.candidates.get_mut("c").unwrap().reopened = true;
    let later = experience(&v, &a, None);
    assert_eq!((later.version.reviews, later.version.accurate), (1, 0));
    assert_eq!(experience(&v, &reviewer, None).personal.accurate, 0);
    assert_eq!(
        (
            later.personal.first_pass,
            later.personal.accepted,
            later.personal.reopened
        ),
        (0, 0, 1)
    );
    assert!(score(&v, &t, &a, &cap, 100, 0).unwrap().probability < before.probability);
}

#[test]
fn shared_bid_history_matches_individual_scores_in_each_domain() {
    let (mut v, a) = recorded();
    let (_, cap, t) = fixtures();
    v.spec.allowed_providers.insert(a.provider.clone());
    v.objectives.insert(
        t.objective.clone(),
        Objective {
            id: t.objective.clone(),
            title: "Several tasks".into(),
            priority: t.priority,
            revision: t.revision,
            created: t.created,
            planned: true,
        },
    );
    for i in 0..24 {
        let mut task = t.clone();
        task.id = format!("new-{i}");
        if i % 2 == 0 {
            task.work.domain = "writing".into();
        }
        v.tasks.insert(task.id.clone(), task);
    }
    let agents = [(a.clone(), cap.clone())];
    for slot in [0, 9] {
        let bids = queue(&v, &agents, 90, slot);
        assert_eq!(bids.len(), 25);
        for bid in bids {
            assert_eq!(
                bid,
                score(&v, &v.tasks[&bid.task], &a, &cap, 90, slot).unwrap()
            );
        }
    }
}
