//! Asking a web address for something, through macOS.

use std::time::Duration;

use block2::RcBlock;
use objc2_foundation::{
    NSData, NSError, NSHTTPURLResponse, NSMutableURLRequest, NSString, NSURL, NSURLErrorTimedOut,
    NSURLResponse, NSURLSession, NSURLSessionConfiguration,
};
use tokio::sync::oneshot;

/// What a server answered.
pub(crate) struct Reply {
    /// The HTTP status.
    pub(crate) status: u16,
    pub(crate) body: Vec<u8>,
}

/// Why there is no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoReply {
    TimedOut,
    Unreachable,
}

/// Gets what is at `url`, within `limit` for all of it. Nothing is cached on this Mac.
pub(crate) async fn get(url: &str, authorization: &str, limit: Duration) -> Result<Reply, NoReply> {
    let replied = start(url, authorization, limit).ok_or(NoReply::Unreachable)?;
    replied.await.unwrap_or(Err(NoReply::Unreachable))
}

/// Starts the request. `None` if this is no address. Apart from `get`, as what macOS needs for
/// it cannot move between threads while waiting.
fn start(
    url: &str,
    authorization: &str,
    limit: Duration,
) -> Option<oneshot::Receiver<Result<Reply, NoReply>>> {
    let url = NSURL::URLWithString(&NSString::from_str(url))?;
    let request = NSMutableURLRequest::requestWithURL(&url);
    request.setValue_forHTTPHeaderField(
        Some(&NSString::from_str(authorization)),
        &NSString::from_str("Authorization"),
    );
    let configuration = NSURLSessionConfiguration::ephemeralSessionConfiguration();
    configuration.setTimeoutIntervalForResource(limit.as_secs_f64());
    let session = NSURLSession::sessionWithConfiguration(&configuration);

    let (reply, replied) = oneshot::channel();
    let reply = std::sync::Mutex::new(Some(reply));
    let done = RcBlock::new(
        move |body: *mut NSData, response: *mut NSURLResponse, error: *mut NSError| {
            // SAFETY: macOS passes either null or an object that lives as long as this call.
            let body = unsafe { body.as_ref() };
            // SAFETY: as above.
            let response = unsafe { response.as_ref() };
            // SAFETY: as above.
            let error = unsafe { error.as_ref() };
            let result = read(body, response, error);
            let waiting = reply.lock().ok().and_then(|mut reply| reply.take());
            if let Some(waiting) = waiting {
                // Nobody may be waiting any more.
                let _ = waiting.send(result);
            }
        },
    );
    // SAFETY: the block holds only the sender behind a mutex, which may be used on any thread.
    let task = unsafe { session.dataTaskWithRequest_completionHandler(&request, &done) };
    task.resume();
    // Without this the session would never be freed.
    session.finishTasksAndInvalidate();
    Some(replied)
}

fn read(
    body: Option<&NSData>,
    response: Option<&NSURLResponse>,
    error: Option<&NSError>,
) -> Result<Reply, NoReply> {
    if let Some(error) = error {
        return Err(if error.code() == NSURLErrorTimedOut {
            NoReply::TimedOut
        } else {
            NoReply::Unreachable
        });
    }
    let response = response
        .and_then(|response| response.downcast_ref::<NSHTTPURLResponse>())
        .ok_or(NoReply::Unreachable)?;
    Ok(Reply {
        status: u16::try_from(response.statusCode()).map_err(|_| NoReply::Unreachable)?,
        body: body.map_or_else(Vec::new, NSData::to_vec),
    })
}
