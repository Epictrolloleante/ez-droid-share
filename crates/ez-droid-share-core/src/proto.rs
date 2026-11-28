//! Tipos generados por prost a partir de los `.proto` en `/proto`.
//!
//! La jerarquía de módulos replica los `package` de cada `.proto`, porque el
//! código generado se referencia entre sí con rutas `super::super::...`.
#![allow(clippy::all, missing_docs, dead_code)]

pub mod securegcm {
    include!(concat!(env!("OUT_DIR"), "/securegcm.rs"));
}

pub mod securemessage {
    include!(concat!(env!("OUT_DIR"), "/securemessage.rs"));
}

pub mod location {
    pub mod nearby {
        pub mod connections {
            include!(concat!(env!("OUT_DIR"), "/location.nearby.connections.rs"));
        }
        pub mod proto {
            pub mod sharing {
                include!(concat!(env!("OUT_DIR"), "/location.nearby.proto.sharing.rs"));
            }
        }
    }
}

pub mod sharing {
    pub mod nearby {
        include!(concat!(env!("OUT_DIR"), "/sharing.nearby.rs"));
    }
}

/// Capa "Nearby Connections" (transporte: conexión, payloads, keep-alive).
pub use location::nearby::connections as conn;
/// Capa "Nearby Sharing" (introducción, aceptar/rechazar, etc.).
pub use sharing::nearby as share;
