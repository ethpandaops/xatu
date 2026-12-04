use std::sync::LazyLock;

use anyhow::{Result, anyhow};
use prost_reflect::{DescriptorPool, DynamicMessage, MessageDescriptor, ReflectMessage};
use xatu_proto::xatu::DecoratedEvent;

static POOL: LazyLock<Result<DescriptorPool, String>> =
    LazyLock::new(|| DescriptorPool::decode(xatu_proto::FILE_DESCRIPTOR_SET).map_err(|e| e.to_string()));

pub(crate) fn pool() -> Result<&'static DescriptorPool> {
    POOL.as_ref().map_err(|e| anyhow!("invalid descriptor set: {e}"))
}

pub fn message_descriptor(name: &str) -> Result<MessageDescriptor> {
    let pool = pool()?;
    pool.get_message_by_name(name)
        .ok_or_else(|| anyhow!("message {name} not found in descriptor set"))
}

/// Clears protobuf fields addressed by dotted proto field-name paths.
pub struct Redacter {
    paths: Vec<String>,
    desc: MessageDescriptor,
}

fn clear_path(msg: &mut DynamicMessage, fields: &[&str]) -> bool {
    let Some((first, rest)) = fields.split_first() else {
        return false;
    };
    let Some(fd) = msg.descriptor().get_field_by_name(first) else {
        return false;
    };
    if !msg.has_field(&fd) {
        return false;
    }
    if rest.is_empty() {
        msg.clear_field(&fd);
        return true;
    }
    match msg.get_field_mut(&fd).as_message_mut() {
        Some(next) => clear_path(next, rest),
        None => false,
    }
}

impl Redacter {
    pub fn new(paths: Vec<String>) -> Result<Self> {
        Ok(Self {
            paths,
            desc: message_descriptor("xatu.DecoratedEvent")?,
        })
    }

    /// Redacts `event` in place and returns the paths that were cleared.
    pub fn apply(&self, event: &mut DecoratedEvent) -> Result<Vec<String>> {
        if self.paths.is_empty() {
            return Ok(Vec::new());
        }
        let mut msg = DynamicMessage::new(self.desc.clone());
        msg.transcode_from(&*event)?;
        let mut removed = Vec::new();
        for path in &self.paths {
            let fields: Vec<&str> = path.split('.').collect();
            if clear_path(&mut msg, &fields) {
                removed.push(path.clone());
            }
        }
        if !removed.is_empty() {
            *event = msg.transcode_to()?;
        }
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use xatu_proto::xatu::{ClientMeta, Meta};

    use super::*;

    #[test]
    fn clears_nested_fields_and_ignores_unknown_paths() {
        let r = Redacter::new(vec!["meta.client.name".into(), "meta.nope".into()]).unwrap();
        let mut ev = DecoratedEvent {
            meta: Some(Meta {
                client: Some(ClientMeta {
                    name: "secret".into(),
                    version: "v".into(),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        let removed = r.apply(&mut ev).unwrap();
        assert_eq!(removed, vec!["meta.client.name".to_string()]);
        let client = ev.meta.unwrap().client.unwrap();
        assert_eq!(client.name, "");
        assert_eq!(client.version, "v");
    }

    #[test]
    fn absent_fields_are_not_reported_as_redacted() {
        let r = Redacter::new(vec!["meta.client.name".into(), "meta.client.version".into()]).unwrap();
        let mut without_meta = DecoratedEvent::default();
        let mut without_name = DecoratedEvent {
            meta: Some(Meta {
                client: Some(ClientMeta {
                    version: "v".into(),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        };

        assert_eq!(r.apply(&mut without_meta).unwrap(), Vec::<String>::new());
        assert_eq!(without_meta, DecoratedEvent::default());
        assert_eq!(
            r.apply(&mut without_name).unwrap(),
            vec!["meta.client.version".to_string()]
        );
    }
}
