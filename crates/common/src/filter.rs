use std::collections::HashSet;

use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use xatu_proto::xatu::{ClientMeta, DecoratedEvent, ModuleName, event::Name as EventName};

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EventFilterConfig {
    pub event_names: Vec<String>,
    pub exclude_event_names: Vec<String>,
    pub modules: Vec<String>,
    pub exclude_modules: Vec<String>,
}

impl EventFilterConfig {
    pub fn validate(&self) -> Result<()> {
        for n in &self.event_names {
            if EventName::from_str_name(n).is_none() {
                bail!("invalid event name: {n}");
            }
        }
        for n in &self.exclude_event_names {
            if EventName::from_str_name(n).is_none() {
                bail!("invalid exclude event name: {n}");
            }
        }
        for m in &self.modules {
            if ModuleName::from_str_name(m).is_none() {
                bail!("invalid module name: {m}");
            }
        }
        for m in &self.exclude_modules {
            if ModuleName::from_str_name(m).is_none() {
                bail!("invalid exclude module name: {m}");
            }
        }
        if !self.event_names.is_empty() && !self.exclude_event_names.is_empty() {
            bail!("eventNames and excludeEventNames are mutually exclusive");
        }
        if !self.modules.is_empty() && !self.exclude_modules.is_empty() {
            bail!("modules and excludeModules are mutually exclusive");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct EventFilter {
    event_names: HashSet<i32>,
    exclude_event_names: HashSet<i32>,
    modules: HashSet<i32>,
    exclude_modules: HashSet<i32>,
}

impl EventFilter {
    pub fn new(config: &EventFilterConfig) -> Result<Self> {
        config
            .validate()
            .map_err(|e| anyhow!("invalid event filter config: {e}"))?;
        let ev = |v: &Vec<String>| {
            v.iter()
                .filter_map(|n| EventName::from_str_name(n).map(|e| e as i32))
                .collect()
        };
        let md = |v: &Vec<String>| {
            v.iter()
                .filter_map(|n| ModuleName::from_str_name(n).map(|e| e as i32))
                .collect()
        };
        Ok(Self {
            event_names: ev(&config.event_names),
            exclude_event_names: ev(&config.exclude_event_names),
            modules: md(&config.modules),
            exclude_modules: md(&config.exclude_modules),
        })
    }

    pub fn is_empty(&self) -> bool {
        self.event_names.is_empty()
            && self.exclude_event_names.is_empty()
            && self.modules.is_empty()
            && self.exclude_modules.is_empty()
    }

    pub fn should_be_dropped(&self, event: &DecoratedEvent) -> Result<bool> {
        self.should_be_dropped_with_client(event, event.meta.as_ref().and_then(|m| m.client.as_ref()))
    }

    /// Like `should_be_dropped` for an event whose client meta is `client`.
    pub fn should_be_dropped_with_client(
        &self,
        event: &DecoratedEvent,
        client: Option<&ClientMeta>,
    ) -> Result<bool> {
        let Some(ev) = event.event.as_ref() else {
            bail!("event.event is nil");
        };
        if self.is_empty() {
            return Ok(false);
        }
        if !self.event_names.is_empty() || !self.exclude_event_names.is_empty() {
            if ev.name == 0 {
                bail!("failed to apply event names filter: event.event.name is invalid");
            }
            if !self.event_names.is_empty() && !self.event_names.contains(&ev.name) {
                return Ok(true);
            }
            if !self.exclude_event_names.is_empty() && self.exclude_event_names.contains(&ev.name) {
                return Ok(true);
            }
        }
        if !self.modules.is_empty() || !self.exclude_modules.is_empty() {
            let module = client.map_or(0, |c| c.module_name);
            if !self.modules.is_empty() {
                return Ok(module == 0 || !self.modules.contains(&module));
            }
            if module != 0 && self.exclude_modules.contains(&module) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
