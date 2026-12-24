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

pub fn answered<T>(
    answer: Result<Result<T, ClientError>, JoinError>,
    refusal: Refusal,
) -> Result<T, String> {
    match answer {
        Ok(answer) => answer.map_err(|error| refusal(&error)),
        Err(error) => Err(error.to_string()),
    }
}
