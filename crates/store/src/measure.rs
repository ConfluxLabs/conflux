//! Device-local measurements. Only task-level resource figures are shared
//! with peers. No provider request, response, credential or endpoint is saved.
use super::*;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct ModelUsage {
    pub agent: Id,
    pub activity: String,
    pub provider: String,
    pub model: String,
    pub calls: u64,
    pub failures: u64,
    pub interruptions: u64,
    pub unreported: u64,
    pub input: u64,
    pub output: u64,
    pub millis: u64,
    pub peak_mib: u64,
    pub updated: u64,
}
impl Store {
    pub fn record_generation(&self, project: &str, mut sample: ModelUsage) -> Result<()> {
        ensure!(
            valid_name(project)
                && valid_name(&sample.agent)
                && valid_name(&sample.provider)
                && !sample.model.is_empty()
                && sample.model.len() <= 160
                && sample.activity.len() <= 48
                && sample.failures <= 1
                && sample.interruptions <= 1
                && sample.unreported <= 1,
            "invalid measurement"
        );
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let row = tx
            .query_row(
                "SELECT data FROM model_usage WHERE project=?1 AND agent=?2 AND activity=?3",
                params![project, sample.agent, sample.activity],
                |r| r.get(0),
            )
            .optional()?;
        let old: ModelUsage = row.map(load).transpose()?.unwrap_or_default();
        sample.calls = old.calls.saturating_add(1);
        sample.failures = old.failures.saturating_add(sample.failures);
        sample.interruptions = old.interruptions.saturating_add(sample.interruptions);
        sample.unreported = old.unreported.saturating_add(sample.unreported);
        sample.input = old.input.saturating_add(sample.input);
        sample.output = old.output.saturating_add(sample.output);
        sample.millis = old.millis.saturating_add(sample.millis);
        sample.peak_mib = old.peak_mib.max(sample.peak_mib);
        sample.updated = now();
        tx.execute(
            "INSERT OR REPLACE INTO model_usage(project,agent,activity,data) VALUES(?1,?2,?3,?4)",
            params![project, sample.agent, sample.activity, bytes(&sample)?],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn generation_stats(&self, project: &str) -> Result<Vec<ModelUsage>> {
        let db = self.db()?;
        let mut stmt =
            db.prepare("SELECT data FROM model_usage WHERE project=?1 ORDER BY agent,activity")?;
        let rows = stmt
            .query_map([project], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<Vec<u8>>>>()?;
        rows.into_iter().map(load).collect()
    }
}
