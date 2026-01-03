#![allow(non_upper_case_globals)]
#![allow(non_camel_case_types)]
#![allow(non_snake_case)]
#![allow(unsafe_op_in_unsafe_fn)]
#![allow(clippy::missing_safety_doc)]
#![allow(unused)]
use std::{fmt::Display, fmt::format};

include!(concat!(env!("OUT_DIR"), "/bindings.rs"));
