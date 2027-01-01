use super::protocol::{BrokerResponse, LaunchRequest, MAX_FRAME_BYTES};
#[cfg(target_os = "linux")]
use interprocess::local_socket::traits::StreamCommon as _;
use interprocess::local_socket::{
    GenericNamespaced, ListenerOptions, Name, Stream, ToNsName as _, traits::Stream as _,
};
#[cfg(not(target_os = "windows"))]
use std::io::Read as _;
use std::io::{self, Write as _};
use std::time::Duration;

/// How long either end waits for the other to send or to take what was sent.
pub(super) const CONNECTION_TIMEOUT: Duration = Duration::from_millis(500);

pub(super) fn local_socket_name(endpoint: &str) -> io::Result<Name<'static>> {
    endpoint
        .to_ns_name::<GenericNamespaced>()
        .map(Name::into_owned)
}

pub(super) fn bind_listener(endpoint: &str) -> io::Result<interprocess::local_socket::Listener> {
    ListenerOptions::new()
        .name(local_socket_name(endpoint)?)
        .reclaim_name(true)
        .create_sync()
}

pub(super) fn connect(endpoint: &str) -> io::Result<Stream> {
    let stream = Stream::connect(local_socket_name(endpoint)?)?;
    #[cfg(target_os = "linux")]
    require_peer(&stream, rustix::process::geteuid())?;
    #[cfg(not(target_os = "windows"))]
    limit_waiting(&stream)?;
    Ok(stream)
}

pub(super) fn send_request(
    stream: &mut Stream,
    request: &LaunchRequest,
) -> io::Result<BrokerResponse> {
    stream.write_all(&request.encode()?)?;
    stream.flush()?;
    // Not before: a pipe that does not block takes a long request in small
    // parts. The window reads it to the end or hangs up.
    #[cfg(target_os = "windows")]
    limit_waiting(stream)?;
    BrokerResponse::decode(&read_frame(stream)?)
}

pub(super) fn receive_request(stream: &mut Stream) -> io::Result<LaunchRequest> {
    #[cfg(target_os = "linux")]
    require_peer(stream, rustix::process::geteuid())?;
    limit_waiting(stream)?;
    LaunchRequest::decode(&read_frame(stream)?)
}

/// Fails unless the other end runs as `user`. The names of abstract sockets have no owner or
/// permissions: every user of the machine can connect to one, or take it first.
#[cfg(target_os = "linux")]
pub(super) fn require_peer(stream: &Stream, user: rustix::process::Uid) -> io::Result<()> {
    if stream.peer_creds()?.euid() == Some(user.as_raw()) {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        "the other end of the launch connection belongs to another user",
    ))
}

#[cfg(not(target_os = "windows"))]
fn limit_waiting(stream: &Stream) -> io::Result<()> {
    stream.set_recv_timeout(Some(CONNECTION_TIMEOUT))?;
    stream.set_send_timeout(Some(CONNECTION_TIMEOUT))
}

/// Named pipes have no timeouts, so [`pipe`] asks again until time is up.
#[cfg(target_os = "windows")]
fn limit_waiting(stream: &Stream) -> io::Result<()> {
    pipe::once_taken(|| stream.set_nonblocking(true))
}

pub(super) fn send_response(stream: &mut Stream, response: &BrokerResponse) -> io::Result<()> {
    let response = response.encode()?;
    #[cfg(target_os = "windows")]
    return pipe::write_all(stream, &response);
    #[cfg(not(target_os = "windows"))]
    stream.write_all(&response).and_then(|()| stream.flush())
}

#[cfg(not(target_os = "windows"))]
fn read_exact(stream: &mut Stream, bytes: &mut [u8]) -> io::Result<()> {
    stream.read_exact(bytes)
}

#[cfg(target_os = "windows")]
use pipe::read_exact;

fn read_frame(stream: &mut Stream) -> io::Result<Vec<u8>> {
    let mut prefix = [0_u8; 4];
    read_exact(stream, &mut prefix)?;
    let length = u32::from_le_bytes(prefix) as usize;
    if length > MAX_FRAME_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "broker frame exceeds the size limit",
        ));
    }
    let mut frame = vec![0_u8; length + 4];
    frame[..4].copy_from_slice(&prefix);
    read_exact(stream, &mut frame[4..])?;
    Ok(frame)
}

/// Reading and writing a pipe that does not block, for as long as the other
/// end may take. A pipe with nothing in it, or no room, passes no bytes.
#[cfg(target_os = "windows")]
mod pipe {
    use super::CONNECTION_TIMEOUT;
    use std::io::{self, Read, Write};
    use std::time::{Duration, Instant};

    const PAUSE: Duration = Duration::from_millis(1);
    /// A pipe takes nothing of a part that is larger than its buffer.
    const PART: usize = 256;
    const ERROR_PIPE_BUSY: i32 = 231;

    /// Does `change` to a pipe. Windows calls a pipe busy and refuses while the
    /// other end has not taken what was sent: that is waited for.
    pub(super) fn once_taken(mut change: impl FnMut() -> io::Result<()>) -> io::Result<()> {
        let started = Instant::now();
        loop {
            match change() {
                Err(error) if is_busy(&error) => {
                    if started.elapsed() >= CONNECTION_TIMEOUT {
                        return Err(io::ErrorKind::TimedOut.into());
                    }
                    std::thread::sleep(PAUSE);
                }
                result => return result,
            }
        }
    }

    fn is_busy(error: &io::Error) -> bool {
        error.raw_os_error() == Some(ERROR_PIPE_BUSY)
    }

    pub(super) fn read_exact(stream: &mut impl Read, bytes: &mut [u8]) -> io::Result<()> {
        let length = bytes.len();
        pass_all(length, |done| stream.read(&mut bytes[done..]))
    }

    pub(super) fn write_all(stream: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
        pass_all(bytes.len(), |done| {
            let end = bytes.len().min(done + PART);
            stream.write(&bytes[done..end])
        })
    }

    /// Calls `pass` with the number of bytes that are through until all
    /// `length` are.
    fn pass_all(length: usize, mut pass: impl FnMut(usize) -> io::Result<usize>) -> io::Result<()> {
        let mut last_passed = Instant::now();
        let mut done = 0;
        while done < length {
            match pass(done) {
                Ok(0) if last_passed.elapsed() >= CONNECTION_TIMEOUT => {
                    return Err(io::ErrorKind::TimedOut.into());
                }
                Ok(0) => std::thread::sleep(PAUSE),
                Ok(passed) => {
                    done += passed;
                    last_passed = Instant::now();
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}
