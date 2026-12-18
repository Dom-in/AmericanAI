//! Integration tests for the planning loop, with a scripted model and
//! in-memory fakes for the company view and the sink. No real model is called.

mod common;

mod apply;
mod approval;
mod flow;
mod injection;
mod persistence;
mod repair;
mod replan;
mod revisions;
mod tokens;
mod validation;
