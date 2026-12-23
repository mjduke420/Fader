//! A channel played by a plugin: which one, and its settings.

use base64::prelude::{Engine as _, BASE64_STANDARD};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::sync::Arc;

/// Longest plugin settings kept in a project, in bytes.
pub const MAX_PLUGIN_STATE: usize = 16 * 1024 * 1024;

/// Which plugin plays a channel. It is named by its id, never by a file: a
/// project from someone else can only ask for plugins installed here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginParams {
    /// The plugin's own id, such as `org.surge-synth-team.surge-xt`.
    pub id: String,
    /// The plugin's name, to say what is missing where it is not installed.
    pub name: String,
    /// The saved sound last picked, for show.
    pub sound: String,
    /// Tells this copy of the plugin from others in the project, wherever
    /// its channel moves to.
    pub uid: u64,
    /// Everything the plugin remembers; empty for its settings when new.
    pub state: PluginState,
}

/// A plugin's settings, in its own format. Cheap to copy, as the project is
/// copied for every undo step. Saved as base64 text.
#[derive(Clone, Default)]
pub struct PluginState(Arc<Vec<u8>>);

impl PluginState {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(Arc::new(bytes))
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl PartialEq for PluginState {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0 == other.0
    }
}

impl std::fmt::Debug for PluginState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PluginState({} bytes)", self.0.len())
    }
}

impl Serialize for PluginState {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&BASE64_STANDARD.encode(self.bytes()))
    }
}

impl<'de> Deserialize<'de> for PluginState {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        let bytes = BASE64_STANDARD
            .decode(text)
            .map_err(serde::de::Error::custom)?;
        Ok(Self::new(bytes))
    }
}

/// Gives every plugin in `plugins` a `uid` of its own, keeping the first
/// holder of each, and drops settings too large to be real.
pub(crate) fn sanitize<'a>(plugins: impl Iterator<Item = &'a mut PluginParams>) {
    let mut plugins: Vec<_> = plugins.collect();
    let mut seen = std::collections::HashSet::new();
    let mut next = plugins.iter().map(|p| p.uid).max().unwrap_or(0);
    for plugin in &mut plugins {
        if plugin.uid == 0 || !seen.insert(plugin.uid) {
            next = (1..)
                .map(|step| next.wrapping_add(step))
                .find(|uid| *uid != 0 && !seen.contains(uid))
                .unwrap_or(1);
            plugin.uid = next;
            seen.insert(next);
        }
        if plugin.state.bytes().len() > MAX_PLUGIN_STATE {
            plugin.state = PluginState::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Channel, Instrument, Project};

    fn uids(project: &Project) -> Vec<u64> {
        project
            .channels
            .iter()
            .filter_map(|c| match &c.instrument {
                Instrument::Plugin(p) => Some(p.uid),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn plugin_settings_survive_saving() {
        let mut project = Project::new();
        let mut channel = Channel::plugin("Lead", "org.test.synth", "Test Synth");
        if let Instrument::Plugin(p) = &mut channel.instrument {
            p.state = PluginState::new((0..=255).collect());
        }
        project.add_channel(channel);
        project.sanitize();
        let json = project.to_json().unwrap();
        assert_eq!(Project::from_json(&json).unwrap(), project);
    }

    #[test]
    fn each_plugin_gets_a_uid_of_its_own_and_keeps_it() {
        let mut project = Project::new();
        for _ in 0..3 {
            project.add_channel(Channel::plugin("P", "a", "A"));
        }
        project.sanitize();
        let first = uids(&project);
        assert_eq!(first, vec![1, 2, 3]);
        project.channels.swap(0, 2);
        project.sanitize();
        assert_eq!(uids(&project), vec![3, 2, 1]);
        let copy = project.channels[0].clone();
        project.add_channel(copy);
        project.sanitize();
        assert_eq!(uids(&project), vec![3, 2, 1, 4]);
    }

    #[test]
    fn damaged_settings_are_an_error_not_a_panic() {
        assert!(serde_json::from_str::<PluginState>("\"not base64!\"").is_err());
    }
}
