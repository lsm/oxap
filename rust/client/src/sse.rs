use std::io::{self, BufRead};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    pub event: String,
    pub data: Vec<u8>,
    pub last_id: Option<String>,
}

pub struct Frames<R> {
    reader: R,
    started: bool,
    event: String,
    data: Vec<u8>,
    data_lines: usize,
    last_id: Option<String>,
}

impl<R: BufRead> Frames<R> {
    pub fn new(reader: R) -> Self {
        Frames {
            reader,
            started: false,
            event: String::new(),
            data: Vec::new(),
            data_lines: 0,
            last_id: None,
        }
    }

    pub fn into_inner(self) -> R {
        self.reader
    }

    pub fn next_frame(&mut self) -> io::Result<Option<Frame>> {
        while let Some(line) = self.read_line()? {
            if line.is_empty() {
                if let Some(frame) = self.dispatch() {
                    return Ok(Some(frame));
                }
                continue;
            }
            self.field(&line);
        }
        Ok(None)
    }

    fn read_byte(&mut self) -> io::Result<Option<u8>> {
        let byte = match self.reader.fill_buf()?.first() {
            Some(byte) => *byte,
            None => return Ok(None),
        };
        self.reader.consume(1);
        Ok(Some(byte))
    }

    fn read_line(&mut self) -> io::Result<Option<Vec<u8>>> {
        let mut line = Vec::new();
        loop {
            match self.read_byte()? {
                None => return Ok(None),
                Some(b'\n') => return Ok(Some(self.open(line))),
                Some(b'\r') => {
                    if self.reader.fill_buf()?.first() == Some(&b'\n') {
                        self.reader.consume(1);
                    }
                    return Ok(Some(self.open(line)));
                }
                Some(byte) => line.push(byte),
            }
        }
    }

    fn open(&mut self, line: Vec<u8>) -> Vec<u8> {
        if self.started {
            return line;
        }
        self.started = true;
        match line.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
            Some(rest) => rest.to_vec(),
            None => line,
        }
    }

    fn field(&mut self, line: &[u8]) {
        if line[0] == b':' {
            return;
        }
        let (name, value) = match line.iter().position(|byte| *byte == b':') {
            Some(at) => {
                let value = &line[at + 1..];
                (&line[..at], value.strip_prefix(b" ").unwrap_or(value))
            }
            None => (line, &[][..]),
        };
        match name {
            b"event" => self.event = String::from_utf8_lossy(value).into_owned(),
            b"data" => {
                if self.data_lines > 0 {
                    self.data.push(b'\n');
                }
                self.data_lines += 1;
                self.data.extend_from_slice(value);
            }
            b"id" if !value.contains(&0) => {
                self.last_id = Some(String::from_utf8_lossy(value).into_owned());
            }
            _ => {}
        }
    }

    fn dispatch(&mut self) -> Option<Frame> {
        let event = std::mem::take(&mut self.event);
        let data = std::mem::take(&mut self.data);
        let last_id = self.last_id.take();
        if std::mem::replace(&mut self.data_lines, 0) == 0 {
            return None;
        }
        let event = if event.is_empty() {
            "message".to_owned()
        } else {
            event
        };
        Some(Frame {
            event,
            data,
            last_id,
        })
    }
}

impl<R: BufRead> Iterator for Frames<R> {
    type Item = io::Result<Frame>;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_frame().transpose()
    }
}
