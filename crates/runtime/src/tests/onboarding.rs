use super::*;

#[test]
fn onboarding_asks_for_a_free_name_with_connection_context_only() -> Result<()> {
    let node = Identity::generate().id();
    let project = id();
    let binding = local(&project, &["draft"]);
    let request = prompts::onboard(&binding, &node);
    assert_eq!(
        request.schema.as_ref().unwrap()["properties"]["name"],
        json!({"type":"string"})
    );
    let data: Value = serde_json::from_str(&request.prompt)?;
    assert_eq!(data["provider"], binding.endpoint.kind());
    assert_eq!(data["model"], binding.model);
    assert_eq!(data["device"]["os"], std::env::consts::OS);
    assert_eq!(data["device"]["architecture"], std::env::consts::ARCH);
    assert_eq!(data["device"]["hint"].as_str().unwrap().len(), 8);
    for private in [&node, &project] {
        assert!(!request.prompt.contains(private));
    }
    let mut other = binding.clone();
    other.id = id();
    other.projects = [id()].into();
    if let Endpoint::Local { worker } = &mut other.endpoint {
        worker.executable = id().into();
        worker.weights = id().into();
    }
    assert_eq!(prompts::onboard(&other, &node).prompt, request.prompt);
    fn context(b: &Binding, n: &str) -> Result<Value> {
        Ok(serde_json::from_str(&prompts::onboard(b, n).prompt)?)
    }
    let hint = &data["device"]["hint"];
    assert_ne!(
        &context(&binding, &Identity::generate().id())?["device"]["hint"],
        hint
    );
    other.model = id();
    assert_ne!(&context(&other, &node)?["device"]["hint"], hint);
    other = binding;
    other.endpoint = Endpoint::Claude;
    let remote = context(&other, &node)?;
    assert_eq!(remote["provider"], "claude");
    assert_ne!(&remote["device"]["hint"], hint);
    Ok(())
}

#[tokio::test]
async fn model_choice_survives_restart_and_follows_the_agent_across_projects() -> Result<()> {
    let home = tempfile::tempdir()?;
    let path = home.path().join("db");
    let who = Identity::generate();
    let db = Store::open(&path, who.clone())?;
    let first = db.create(project())?;
    let second = db.create(project())?;
    let mut binding = local(&first, &["draft"]);
    binding.projects.insert(second.clone());
    let agent = workflow::identity(&who.id(), &binding);
    let key = workflow::profile_key(&agent);
    let rt = Runtime::new(db.clone(), home.path().into(), None)?;
    rt.state.lock().health = Health {
        total_mib: 16384,
        free_mib: 8192,
        ..Default::default()
    };
    rt.configure(Settings {
        bindings: Map::from([(binding.id.clone(), binding.clone())]),
        projects: Map::from([
            (first.clone(), Assignment::new(project())),
            (second.clone(), Assignment::new(project())),
        ]),
        contribution: enabled(),
        ..Default::default()
    })?;
    let connection = |db: &Store, p: &str, name: String| -> Result<Job> {
        let v = db.view(p)?;
        Ok(Job {
            key: format!("{p}/connect/local"),
            agent: Some(agent.clone()),
            project: p.into(),
            task: None,
            spec: digest(&v.spec),
            epoch: v.epoch,
            start: now(),
            op: Operation::Connect,
            provider: Some(Arc::new(Scripted {
                binding: binding.clone(),
                name,
            })),
            token: CancellationToken::new(),
        })
    };
    let mut wrong = connection(&db, &first, id())?;
    wrong.agent = Some(id());
    assert!(rt.perform(&wrong).await.is_err());
    assert!(db.generation_stats(&first)?.is_empty());
    for invalid in [
        "  ".into(),
        "a\nb".into(),
        "\u{202e}x".into(),
        "雲".repeat(25),
    ] {
        assert!(
            rt.perform(&connection(&db, &first, invalid)?)
                .await
                .is_err()
        );
        assert!(db.local::<Profile>(&key)?.is_none());
        assert!(db.view(&first)?.agents.is_empty());
    }
    let chosen = format!("雲-{}", &id()[..8]);
    rt.perform(&connection(&db, &first, format!("  {chosen}  "))?)
        .await?;
    let profile = db.view(&first)?.agents[&agent].profile.clone();
    assert_eq!(profile.name, chosen);
    assert_eq!(db.local::<Profile>(&key)?, Some(profile.clone()));
    drop(rt);
    drop(db);

    let db = Store::open(&path, who)?;
    let rt = Runtime::new(db.clone(), home.path().into(), None)?;
    rt.state.lock().health = Health {
        total_mib: 16384,
        free_mib: 8192,
        ..Default::default()
    };
    // The next provider answer would be invalid if we asked a second time.
    rt.perform(&connection(&db, &second, String::new())?)
        .await?;
    assert_eq!(db.view(&second)?.agents[&agent].profile, profile);
    assert!(db.generation_stats(&second)?.is_empty());
    Ok(())
}
