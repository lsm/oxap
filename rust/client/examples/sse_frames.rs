use std::io::{self, BufReader, Write};
use std::process::ExitCode;

use oxap_client::Frames;

fn main() -> ExitCode {
    let mut out = io::stdout().lock();
    for frame in Frames::new(BufReader::new(io::stdin().lock())) {
        let frame = match frame {
            Ok(frame) => frame,
            Err(err) => {
                eprintln!("sse_frames: {err}");
                return ExitCode::FAILURE;
            }
        };
        let event = String::from_utf8_lossy(&frame.event);
        let id = String::from_utf8_lossy(frame.last_id.as_deref().unwrap_or(b"-"));
        let data = String::from_utf8_lossy(&frame.data).replace('\n', "\\n");
        if writeln!(out, "{event}\t{id}\t{data}")
            .and_then(|()| out.flush())
            .is_err()
        {
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}
