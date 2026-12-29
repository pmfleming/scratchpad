use super::protocol::{BrokerResponse, LaunchRequest, MAX_FRAME_BYTES};
#[cfg(target_os = "linux")]
use interprocess::local_socket::traits::StreamCommon as _;
use interprocess::local_socket::{
    GenericNamespaced, ListenerOptions, Name, Stream, ToNsName as _, traits::Stream as _,
};
use std::io::{self, Read, Write};
#[cfg(not(target_os = "windows"))]
use std::time::Duration;

#[cfg(not(target_os = "windows"))]
const CONNECTION_TIMEOUT: Duration = Duration::from_millis(500);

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
    configure_timeouts(&stream)?;
    Ok(stream)
}

pub(super) fn send_request(
    stream: &mut Stream,
    request: &LaunchRequest,
) -> io::Result<BrokerResponse> {
    write_frame(stream, &request.encode()?)?;
    BrokerResponse::decode(&read_frame(stream)?)
}

pub(super) fn receive_request(stream: &mut Stream) -> io::Result<LaunchRequest> {
    #[cfg(target_os = "linux")]
    require_peer(stream, rustix::process::geteuid())?;
    #[cfg(not(target_os = "windows"))]
    configure_timeouts(stream)?;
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
fn configure_timeouts(stream: &Stream) -> io::Result<()> {
    stream.set_recv_timeout(Some(CONNECTION_TIMEOUT))?;
    stream.set_send_timeout(Some(CONNECTION_TIMEOUT))
}

pub(super) fn send_response(stream: &mut Stream, response: &BrokerResponse) -> io::Result<()> {
    write_frame(stream, &response.encode()?)
}

fn write_frame(stream: &mut Stream, frame: &[u8]) -> io::Result<()> {
    stream.write_all(frame)?;
    stream.flush()
}

fn read_frame(stream: &mut Stream) -> io::Result<Vec<u8>> {
    let mut prefix = [0_u8; 4];
    stream.read_exact(&mut prefix)?;
    let length = u32::from_le_bytes(prefix) as usize;
    if length > MAX_FRAME_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "broker frame exceeds the size limit",
        ));
    }
    let mut frame = vec![0_u8; length + 4];
    frame[..4].copy_from_slice(&prefix);
    stream.read_exact(&mut frame[4..])?;
    Ok(frame)
}
