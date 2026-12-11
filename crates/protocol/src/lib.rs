//! The GoldSrc network protocol, version 48: server messages as a client
//! reads them.

pub mod bits;
pub mod client;
pub mod delta;
pub mod netchan;
pub mod state;
pub mod temp_entity;
pub mod wire;

use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum ProtocolError {
    /// A read went past the end of the message.
    Overflow,
    BadProtocol(i32),
    Bad(&'static str),
    BadDelta(String),
    MissingTable(&'static str),
    UnknownCommand(u8),
    UnknownTempEntity(u8),
    InCommand {
        command: u8,
        error: Box<ProtocolError>,
    },
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            ProtocolError::Overflow => write!(f, "read past the end of the message"),
            ProtocolError::BadProtocol(version) => write!(f, "protocol {version}, not 48 or 248"),
            ProtocolError::Bad(what) => write!(f, "bad {what}"),
            ProtocolError::BadDelta(name) => write!(f, "bad delta field {name:?}"),
            ProtocolError::MissingTable(name) => write!(f, "no delta description {name}"),
            ProtocolError::UnknownCommand(command) => write!(f, "unknown command {command}"),
            ProtocolError::UnknownTempEntity(kind) => write!(f, "unknown temp entity {kind}"),
            ProtocolError::InCommand { command, error } => write!(f, "command {command}: {error}"),
        }
    }
}

impl std::error::Error for ProtocolError {}
