//! Checkout templates for the Conflux source. The caller pins reviewed commits.
//! Loading one of these specifications does not select a source directory,
//! grant compute, import files, or authorize application updates.
use super::*;

const READ_ONLY: &str = include_str!("../../../examples/conflux.json");
const PROPOSAL: &str = include_str!("../../../examples/conflux-regression.json");
const OBJECTIVE: &str = include_str!("../../../examples/conflux-regression.txt");

pub fn conflux_template(proposal: bool) -> Result<ProjectSpec> {
    let spec: ProjectSpec = serde_json::from_str(if proposal { PROPOSAL } else { READ_ONLY })?;
    spec.check()?;
    let [repo] = spec.repos.as_slice() else {
        anyhow::bail!("the Conflux example needs exactly one source repository");
    };
    ensure!(
        !spec.publish
            && spec.allowed_providers == ["local".into()].into()
            && repo.name == "conflux"
            && repo.remote == "ConfluxLabs/conflux"
            && repo.inputs.len() == 3
            && if proposal {
                repo.writable == ["crates/providers/tests/thread_budget.rs"]
            } else {
                repo.writable.is_empty()
            }
            && repo.inputs.iter().all(|path| {
                repo.writable.contains(path)
                    || spec
                        .protected_paths
                        .contains(&format!("{}/{path}", repo.name))
            })
            && repo.writable.iter().all(|path| repo.inputs.contains(path)),
        "expected a protected, local-only Conflux example"
    );
    Ok(spec)
}

/// The suggestion is inert text. A new checkout can set its own name,
/// branch, revision and stricter model policy. Never infer a suggestion
/// from a project name or from a writable path alone.
pub fn suggested_objective(spec: &ProjectSpec) -> Option<&'static str> {
    static EXAMPLE: std::sync::OnceLock<Option<ProjectSpec>> = std::sync::OnceLock::new();
    let expected = EXAMPLE.get_or_init(|| conflux_template(true).ok());
    let mut exercise = expected.as_ref()?.clone();
    let [repo] = spec.repos.as_slice() else {
        return None;
    };
    exercise.repos[0].revision.clone_from(&repo.revision);
    exercise.repos[0].branch.clone_from(&repo.branch);
    exercise.name.clone_from(&spec.name);
    exercise
        .allowed_model_licenses
        .clone_from(&spec.allowed_model_licenses);
    exercise
        .allowed_providers
        .clone_from(&spec.allowed_providers);
    (exercise == *spec && spec.require_pinned().is_ok()).then(|| OBJECTIVE.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_test_prompt_only_applies_to_its_original_scope() -> Result<()> {
        let baseline = conflux_template(false)?;
        let mut spec = conflux_template(true)?;
        assert_eq!(baseline.repos[0].revision, spec.repos[0].revision);
        assert!(suggested_objective(&baseline).is_none());
        assert!(suggested_objective(&spec).is_none());
        spec.repos[0].revision = "b".repeat(40);
        let goal = suggested_objective(&spec).unwrap();
        assert!(goal.starts_with(&format!("Create {}.", spec.repos[0].writable[0])));
        let file = EditWindow::new_file(&spec.repos[0].writable[0], goal, 1024).unwrap();
        assert_eq!(file.function(), Some("odd_thread_budget"));
        assert!(!file.original().contains("assert_eq!"));
        spec.checks[0].argv.push("different".into());
        assert!(suggested_objective(&spec).is_none());
        spec.checks[0].argv.pop();
        spec.repos[0].inputs.push("extra".into());
        assert!(suggested_objective(&spec).is_none());
        Ok(())
    }
}
