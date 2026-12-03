#![cfg(oxap_grant_channel)]

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use oxap_serve::grant::{Channel, Refusal, VALUE_LIMIT};

fn write(channel: &Channel, bytes: &[u8]) {
    let mut stream = UnixStream::connect(channel.path()).unwrap();
    stream.write_all(bytes).unwrap();
}

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(5)
}

#[test]
fn a_value_written_after_the_nonce_is_received_and_the_socket_then_destroyed() {
    let channel = Channel::open().unwrap();
    let socket = channel.path().to_owned();
    write(&channel, b"n1\nsk-value\nwith a newline");
    let received = channel.receive("n1", soon(), &|| false);
    assert_eq!(received, Ok(b"sk-value\nwith a newline".to_vec()));
    assert!(!socket.exists());
    assert!(!socket.parent().unwrap().exists());
    assert!(UnixStream::connect(&socket).is_err());
}

#[test]
fn a_connection_naming_another_nonce_is_rejected() {
    let channel = Channel::open().unwrap();
    write(&channel, b"n2\nsk-value");
    assert_eq!(
        channel.receive("n1", soon(), &|| false),
        Err(Refusal::Rejected)
    );
}

#[test]
fn a_connection_closed_without_a_value_is_rejected() {
    let channel = Channel::open().unwrap();
    write(&channel, b"n1\n");
    assert_eq!(
        channel.receive("n1", soon(), &|| false),
        Err(Refusal::Rejected)
    );
    let channel = Channel::open().unwrap();
    write(&channel, b"n1");
    assert_eq!(
        channel.receive("n1", soon(), &|| false),
        Err(Refusal::Rejected)
    );
}

#[test]
fn a_value_over_the_limit_is_rejected() {
    let channel = Channel::open().unwrap();
    let mut oversized = b"n1\n".to_vec();
    oversized.resize(3 + VALUE_LIMIT + 1, b'x');
    let path = channel.path().to_owned();
    let writer = std::thread::spawn(move || {
        let mut stream = UnixStream::connect(path).unwrap();
        let _ = stream.write_all(&oversized);
    });
    assert_eq!(
        channel.receive("n1", soon(), &|| false),
        Err(Refusal::Rejected)
    );
    writer.join().unwrap();
}

#[test]
fn nothing_arriving_by_the_deadline_is_late() {
    let channel = Channel::open().unwrap();
    let deadline = Instant::now() + Duration::from_millis(100);
    assert_eq!(
        channel.receive("n1", deadline, &|| false),
        Err(Refusal::Late)
    );
    let channel = Channel::open().unwrap();
    let _held = UnixStream::connect(channel.path()).unwrap();
    let deadline = Instant::now() + Duration::from_millis(100);
    assert_eq!(
        channel.receive("n1", deadline, &|| false),
        Err(Refusal::Late)
    );
}

#[test]
fn a_cancelled_grant_binds_nothing() {
    let channel = Channel::open().unwrap();
    write(&channel, b"n1\nsk-value");
    assert_eq!(
        channel.receive("n1", soon(), &|| true),
        Err(Refusal::Cancelled)
    );
}

#[test]
fn the_socket_and_its_directory_are_owner_only_and_removed_with_the_channel() {
    let channel = Channel::open().unwrap();
    let socket = channel.path().to_owned();
    let directory = socket.parent().unwrap().to_owned();
    let mode =
        |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&directory), 0o700);
    assert_eq!(mode(&socket), 0o600);
    let other = Channel::open().unwrap();
    assert_ne!(other.path(), socket.as_path());
    drop(channel);
    assert!(!socket.exists());
    assert!(!directory.exists());
}
