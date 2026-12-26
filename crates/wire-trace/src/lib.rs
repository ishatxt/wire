//! Deterministic macro recorder, microsecond latency flamegraphs, and replay engine.

pub mod recorder;
pub mod replay;

pub use recorder::{TraceRecorder, TraceSpan, TraceSummary};
pub use replay::{replay_trace, ReplayReport, ReplayStepResult};
