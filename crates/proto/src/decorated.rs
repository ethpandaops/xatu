use crate::{
    Timestamp,
    xatu::{ClientMeta, DecoratedEvent, Event, Meta, decorated_event::Data, event::Name},
};

impl DecoratedEvent {
    /// The event `name` at `date_time` from `client`, with a random (v4) UUID
    /// as its id.
    pub fn new(name: Name, date_time: impl Into<Timestamp>, client: ClientMeta, data: Data) -> Self {
        Self::with_id(name, date_time, uuid::Uuid::new_v4().to_string(), client, data)
    }

    /// The event `name` at `date_time` from `client` with the id `id`.
    pub fn with_id(
        name: Name,
        date_time: impl Into<Timestamp>,
        id: String,
        client: ClientMeta,
        data: Data,
    ) -> Self {
        Self {
            event: Some(Event {
                name: name as i32,
                date_time: Some(date_time.into()),
                id,
            }),
            meta: Some(Meta {
                client: Some(client),
                server: None,
            }),
            data: Some(data),
        }
    }
}
