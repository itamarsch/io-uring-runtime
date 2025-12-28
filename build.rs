use std::{env, path::PathBuf};

use bindgen::callbacks::{IntKind, ParseCallbacks};

fn main() {
    let bindings = bindgen::Builder::default()
        .header("io_uring.h")
        // Tell cargo to invalidate the built crate whenever any of the
        // included header files changed.
        .parse_callbacks(Box::new(bindgen::CargoCallbacks::default()))
        .parse_callbacks(Box::new(ZeroCopyDeriveCallback))
        .parse_callbacks(Box::new(ConstCallback))
        .generate()
        .expect("Unable to generate bindings");

    // Write the bindings to the $OUT_DIR/bindings.rs file.
    let out_path = PathBuf::from(env::var("OUT_DIR").unwrap());
    bindings
        .write_to_file(out_path.join("bindings.rs"))
        .expect("Couldn't write bindings!");
}

#[derive(Debug)]
struct ZeroCopyDeriveCallback;

const STRUCTS_FOR_DERIVE: [&'static str; 3] =
    ["io_uring_params", "io_sqring_offsets", "io_cqring_offsets"];

impl ParseCallbacks for ZeroCopyDeriveCallback {
    fn add_derives(&self, i: &bindgen::callbacks::DeriveInfo<'_>) -> Vec<String> {
        if STRUCTS_FOR_DERIVE.contains(&i.name) {
            vec![
                "zerocopy_derive::FromBytes".to_string(),
                "zerocopy_derive::IntoBytes".to_string(),
                "zerocopy_derive::Immutable".to_string(),
                "zerocopy_derive::KnownLayout".to_string(),
            ]
        } else {
            Default::default()
        }
    }
}

#[derive(Debug)]
struct ConstCallback;

impl ParseCallbacks for ConstCallback {
    fn int_macro(&self, name: &str, _: i64) -> Option<IntKind> {
        match name {
            "IORING_OFF_SQ_RING" | "IORING_OFF_SQES" => Some(IntKind::U64), // change type
            _ => None,
        }
    }
}
