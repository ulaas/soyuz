//! Admission rules, implemented in [`crate::engine`] (`Inner::admit`,
//! `Inner::compute_lanes`) because they operate directly on the engine state:
//!
//! * a queued job starts when `active < max_parallel` (active = `Planning | Running |
//!   Finishing`; `Paused`/`WaitingForUser` do not count), its lane is free
//!   (`PerDevice` → `(src_dev, dst_dev)` of its first/last touched root, `Serial` → one
//!   global lane, `Parallel` → no lane; only *active* jobs occupy a lane), and it does not
//!   clash ([`crate::claims`]) with a started, unfinished job (paused and waiting jobs
//!   included) or with a job ahead of it in the queue that could not start in this pass
//!   (keeps submission order on the same items);
//! * an instant job (`JobOptions::instant`) needs no lane and no slot and takes none from
//!   the others; new items and attribute changes ignore clashes with ordinary jobs too;
//! * queue order = `(Priority desc, submission asc)`, changed by `set_priority`,
//!   `move_in_queue` and `start_now` (front of the queue, bypasses lane and
//!   `max_parallel` once; clashes are still enforced);
//! * `JobOptions::queue == PerDevice` (the default) defers to `EngineConfig::default_queue`.
