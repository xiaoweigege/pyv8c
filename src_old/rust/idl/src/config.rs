//! Browser inputs and Profile overrides. Only the plan is shared across Browsers.
use crate::{
    Environment, ResolvedPlan,
    environment::{self, EnvironmentPatch},
    read,
};
use anyhow::{Context, Result};
use std::{path::Path, sync::Arc};
pub struct BrowserConfig {
    pub plan: Arc<ResolvedPlan>,
    pub environment: Arc<Environment>,
}
impl BrowserConfig {
    pub fn load(path: &Path, environment: &Path) -> Result<Self> {
        Self::from_input(path, environment, None)
    }
    pub fn read_environment(path: &Path) -> Result<String> {
        Ok(String::from_utf8(read(path)?)?)
    }
    pub fn from_input(path: &Path, default_env: &Path, input: Option<&str>) -> Result<Self> {
        let plan = ResolvedPlan::load(path)?;
        let mut settings = serde_json::from_slice(&read(default_env)?)?;
        environment::validate(&settings)?;
        if let Some(text) = input {
            environment::EnvironmentPatch::new(serde_json::from_str(text)?, &settings)?
                .apply(&mut settings);
        }
        Ok(Self {
            environment: Environment::build(settings, &plan)?,
            plan,
        })
    }

    pub fn profile(&self, input: Option<&str>) -> Result<Arc<Environment>> {
        let Some(text) = input else {
            return Ok(self.environment.clone());
        };
        let patch = EnvironmentPatch::new(
            serde_json::from_str(text).context("profile environment")?,
            self.environment.settings(),
        )?;
        if patch.is_empty() {
            return Ok(self.environment.clone());
        }
        let mut settings = self.environment.settings().clone();
        patch.apply(&mut settings);
        Environment::build(settings, &self.plan)
    }
}
