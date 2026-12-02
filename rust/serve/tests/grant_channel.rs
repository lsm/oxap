#![cfg(unix)]

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use oxap_serve::grant::{Channel, VALUE_LIMIT};

fn write(channel: &Channel, bytes: &[u8]) {
    let mut stream = UnixStream::connect(channel.path()).unwrap();
    stream.write_all(bytes).unwrap();
}

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(5)
}

#[test]
fn a_value_written_after_the_nonce_is_received() {
    let channel = Channel::open().unwrap();
    write(&channel, b"n1\nsk-value\nwith a newline");
    let received = channel.receive("n1", soon(), &|| false);
    assert_eq!(received.as_deref(), Some(&b"sk-value\nwith a newline"[..]));
}

#[test]
fn a_connection_naming_another_nonce_is_refused() {
    let channel = Channel::open().unwrap();
    write(&channel, b"n2\nsk-value");
    assert_eq!(channel.receive("n1", soon(), &|| false), None);
}

#[test]
fn a_connection_closed_without_a_value_is_refused() {
    let channel = Channel::open().unwrap();
    write(&channel, b"n1\n");
    assert_eq!(channel.receive("n1", soon(), &|| false), None);
    let channel = Channel::open().unwrap();
    write(&channel, b"n1");
    assert_eq!(channel.receive("n1", soon(), &|| false), None);
}

#[test]
fn a_value_over_the_limit_is_refused() {
    let channel = Channel::open().unwrap();
    let mut oversized = b"n1\n".to_vec();
    oversized.resize(3 + VALUE_LIMIT + 1, b'x');
    let path = channel.path().to_owned();
    let writer = std::thread::spawn(move || {
        let mut stream = UnixStream::connect(path).unwrap();
        let _ = stream.write_all(&oversized);
    });
    assert_eq!(channel.receive("n1", soon(), &|| false), None);
    writer.join().unwrap();
}

#[test]
fn nothing_arriving_by_the_deadline_is_refused() {
    let channel = Channel::open().unwrap();
    let started = Instant::now();
    let deadline = started + Duration::from_millis(100);
    assert_eq!(channel.receive("n1", deadline, &|| false), None);
    let _held = UnixStream::connect(channel.path()).unwrap();
    assert_eq!(
        channel.receive("n1", Instant::now() + Duration::from_millis(100), &|| false),
        None
    );
}

#[test]
fn a_cancelled_grant_binds_nothing() {
    let channel = Channel::open().unwrap();
    write(&channel, b"n1\nsk-value");
    assert_eq!(channel.receive("n1", soon(), &|| true), None);
}

#[test]
fn the_channel_directory_is_owner_only_and_removed_with_the_channel() {
    let channel = Channel::open().unwrap();
    let socket = channel.path().to_owned();
    let directory = socket.parent().unwrap().to_owned();
    let mode = std::fs::metadata(&directory).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
    assert!(socket.exists());
    let other = Channel::open().unwrap();
    assert_ne!(other.path(), socket.as_path());
    drop(channel);
    assert!(!socket.exists());
    assert!(!directory.exists());
}
