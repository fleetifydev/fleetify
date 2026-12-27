//! Calls that the core makes for a view.

use std::future::Future;

use fleetify_client::ClientError;
use tokio::runtime::Handle;
use tokio::task::JoinError;

/// What is said of a call that didn't work.
pub type Refusal = fn(&ClientError) -> String;

/// Has the core make a call. It is made whether its answer is waited for or
/// not.
pub fn ask<T: Send + 'static>(
    runtime: &Handle,
    refusal: Refusal,
    call: impl Future<Output = Result<T, ClientError>> + Send + 'static,
) -> impl Future<Output = Result<T, String>> {
    let call = runtime.spawn(call);
    async move { answered(call.await, refusal) }
}

/// Has the core do something. It is done whether that is waited for or not.
pub fn run<T: Send + 'static>(
    runtime: &Handle,
    work: impl Future<Output = Result<T, String>> + Send + 'static,
) -> impl Future<Output = Result<T, String>> {
    let work = runtime.spawn(work);
    async move { done(work.await) }
}

pub fn done<T>(answer: Result<Result<T, String>, JoinError>) -> Result<T, String> {
    answer.unwrap_or_else(|error| Err(error.to_string()))
}

pub fn answered<T>(
    answer: Result<Result<T, ClientError>, JoinError>,
    refusal: Refusal,
) -> Result<T, String> {
    match answer {
        Ok(answer) => answer.map_err(|error| refusal(&error)),
        Err(error) => Err(error.to_string()),
    }
}
