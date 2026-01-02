mod core;

mod consumer;
mod publisher;
mod submitter;

use std::{io, sync::Arc};

pub use consumer::Consumer;
pub use publisher::Publisher;
pub use submitter::Submitter;

pub fn io_uring() -> io::Result<(Consumer, Publisher, Submitter)> {
    let core = Arc::new(core::IoUringCore::new()?);
    Ok((
        Consumer::new(core.clone()),
        Publisher::new(core.clone()),
        Submitter::new(core),
    ))
}
