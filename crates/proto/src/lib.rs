#![allow(
    clippy::all,
    clippy::pedantic,
    clippy::allow_attributes_without_reason,
    unreachable_pub,
    unused_qualifications,
    rust_2018_idioms,
    non_camel_case_types,
    deprecated,
    rustdoc::invalid_html_tags,
    reason = "prost, tonic and pbjson generated code"
)]

#[doc(hidden)]
pub use number::NumberDeserialize;
pub use pbjson_types;
pub use timestamp::{Timestamp, TimestampOutOfRange};

mod decorated;
mod number;
mod timestamp;
pub mod wrappers;

pub const FILE_DESCRIPTOR_SET: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/xatu_descriptor.bin"));

pub mod xatu {
    include!(concat!(env!("OUT_DIR"), "/xatu.rs"));
    include!(concat!(env!("OUT_DIR"), "/xatu.serde.rs"));

    pub mod eth {
        pub mod v1 {
            include!(concat!(env!("OUT_DIR"), "/xatu.eth.v1.rs"));
            include!(concat!(env!("OUT_DIR"), "/xatu.eth.v1.serde.rs"));
        }
        pub mod v2 {
            include!(concat!(env!("OUT_DIR"), "/xatu.eth.v2.rs"));
            include!(concat!(env!("OUT_DIR"), "/xatu.eth.v2.serde.rs"));
        }
    }
    pub mod libp2p {
        include!(concat!(env!("OUT_DIR"), "/xatu.libp2p.rs"));
        include!(concat!(env!("OUT_DIR"), "/xatu.libp2p.serde.rs"));
        pub mod gossipsub {
            pub mod eth {
                include!(concat!(env!("OUT_DIR"), "/xatu.libp2p.gossipsub.eth.rs"));
                include!(concat!(env!("OUT_DIR"), "/xatu.libp2p.gossipsub.eth.serde.rs"));
            }
        }
    }
    pub mod mevrelay {
        include!(concat!(env!("OUT_DIR"), "/xatu.mevrelay.rs"));
        include!(concat!(env!("OUT_DIR"), "/xatu.mevrelay.serde.rs"));
    }
    pub mod noderecord {
        include!(concat!(env!("OUT_DIR"), "/xatu.noderecord.rs"));
        include!(concat!(env!("OUT_DIR"), "/xatu.noderecord.serde.rs"));
    }
    pub mod telemetry {
        include!(concat!(env!("OUT_DIR"), "/xatu.telemetry.rs"));
        include!(concat!(env!("OUT_DIR"), "/xatu.telemetry.serde.rs"));
        pub mod cl {
            include!(concat!(env!("OUT_DIR"), "/xatu.telemetry.cl.rs"));
            include!(concat!(env!("OUT_DIR"), "/xatu.telemetry.cl.serde.rs"));
        }
        pub mod metrics {
            include!(concat!(env!("OUT_DIR"), "/xatu.telemetry.metrics.rs"));
            include!(concat!(env!("OUT_DIR"), "/xatu.telemetry.metrics.serde.rs"));
        }
        pub mod orbit {
            include!(concat!(env!("OUT_DIR"), "/xatu.telemetry.orbit.rs"));
            include!(concat!(env!("OUT_DIR"), "/xatu.telemetry.orbit.serde.rs"));
        }
        pub mod pq {
            include!(concat!(env!("OUT_DIR"), "/xatu.telemetry.pq.rs"));
            include!(concat!(env!("OUT_DIR"), "/xatu.telemetry.pq.serde.rs"));
        }
    }
}
