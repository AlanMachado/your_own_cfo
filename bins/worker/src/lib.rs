//! your_own_cfo worker library. The binary in `main.rs` is a thin command-line wrapper;
//! keeping the logic here lets integration tests in `tests/` use it.

pub mod decision;
pub mod queue_loop;
pub mod retention;
pub mod safe_zip;
pub mod settings;
pub mod tasks;
