#![forbid(unsafe_code)]
#![allow(clippy::needless_range_loop)] // hot loops index several arrays in lockstep
#![allow(clippy::type_complexity)] // parser signatures return borrowed chunk views

//! LDSA reference core — container, frame model and scalar codec.
//!
//! This crate is deliberately scalar and has **zero dependencies outside the
//! Rust standard library**: it must stay free of
//! processor intrinsics, architecture-specific code and thread pools. That is
//! the whole reference implementation, not a feature-limited preview.
//!
//! The wire format is **LDSA** (Leviathan Delta-Sigma Audio), magic `LDSA`,
//! extension `.ldsa`. The optional metadata companion is **LDSAM**, extension
//! `.ldsam`, magic `LDSM`.
//!
//! # Examples
//!
//! Build a two-channel container from planar bytes and round-trip it:
//!
//! ```
//! let c = ldsa_core::format::from_planar(
//!     &[vec![0x69u8; 4096], vec![0x96u8; 4096]],
//!     2_822_400,
//!     4096,
//!     0,
//! );
//! let bytes = ldsa_core::format::try_encode(&c).expect("valid container");
//! let back = ldsa_core::decode(&bytes).expect("decode");
//! assert_eq!(back.frames[0].payload, c.frames[0].payload);
//! ```

pub mod canonical;
pub mod codec;
pub mod dff;
pub mod dsf;
pub mod fir;
pub mod format;
pub mod frame;
pub mod ldsam;
pub mod sha256;
pub mod stream;

pub use dff::{from_dff, read_dff};
pub use dsf::{from_dsf, read_dsf, to_dsf, write_dsf, Dsf};
pub use format::{
    crc32c, decode, decode_frames, decode_header, density, encode, Container, EncodeConfig, Frame,
    Superblock,
};
pub use ldsam::{Ldsam, LDSAM_HEADER_LEN};
