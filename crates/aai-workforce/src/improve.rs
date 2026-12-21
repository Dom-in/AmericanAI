//! The learning loop: record what went wrong, work out the likely cause,
//! turn it into one improvement, and see whether later similar work went
//! better.
//!
//! * [`cause`] works out the likely cause from recorded facts by fixed rules.
//!   No model is asked, so learning costs nothing and runs nowhere else.
//! * [`measure`] compares later work that was given a lesson with the work
//!   before it, in counts of tasks. Below enough comparable work it says so.
//! * `store` and `read` keep it all (migration 0129) with a history that
//!   every change is added to.
//! * `service` is the loop itself, on [`crate::LessonRecorder`]; `owner` is
//!   what the owner decides about its results, and `share` passes a lesson on
//!   to colleagues when the owner says so.
//!
//! Work done again and again (`repeat`) becomes a drafted skill that waits
//! for the owner.
//!
//! `chat` keeps a correction the owner wrote in the chat, when the owner
//! presses the button for it.
//!
//! `best` sets employees and models side by side per kind of work.
//!
//! What an improvement can be is narrow on purpose. A *lesson* is reference
//! text for one employee's later runs, in the fenced block of
//! [`crate::LearningPreparer`]. *Advice* is a line on the owner's screen; the
//! application never acts on it. Nothing here can touch permissions,
//! approvals, budgets, credentials, an employee's instructions or its model.
//!
//! What goes wrong is often described by text the application did not write:
//! a provider's error, a coding app's summary, a web page. None of it is read
//! or kept here. A lesson from a failure is always the application's own
//! wording; the only outside value in it is a tool's name, and only a plain one.

mod best;
pub mod cause;
mod chat;
mod effort;
pub mod measure;
mod model;
mod months;
mod owner;
mod read;
mod repeat;
mod screen;
mod service;
mod share;
mod store;

pub use best::{Best, BestFor, Candidate, Compared, ENOUGH_TASKS};
pub use cause::{FailureFacts, FailureRule};
pub use chat::{CHAT_LESSON_KNOWN, CHAT_LESSON_OFF, CHAT_LESSON_ORDERS, ChatCorrection, ChatWork};
pub use effort::Effort;
pub use measure::{Measure, Tally, Verdict};
pub use model::{
    CompanyLearning, FailureItem, LearnedAction, LearnedEvent, LearnedId, LearnedItem, LearnedKind,
    LearnedState,
};
pub use owner::LESSON_MAX_CHARS;
pub use repeat::{NewRepeat, REPEATED_TIMES, RepeatedWork};
pub(crate) use screen::gives_orders;
pub use share::ShareTarget;
pub(crate) use store::ImproveStore;
