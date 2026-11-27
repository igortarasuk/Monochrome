use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use zeroize::Zeroizing;

use super::proto::{self, RpcError};

const MAX_REPLY: u64 = 64 * 1024 * 1024;

const SECRET_REPLY: usize = 1024 * 1024;

#[derive(serde::Deserialize)]
struct Head {
    #[serde(default)]
    id: Value,
    #[serde(default)]
    error: Option<serde::de::IgnoredAny>,
}

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("monochrome is not running (no socket at {0})")]
    NotRunning(PathBuf),
    #[error("socket: {0}")]
    Io(#[from] io::Error),
    #[error("bad reply: {0}")]
    Protocol(String),
    #[error("{0}")]
    Rpc(RpcError),
}

pub struct Client {
    writer: UnixStream,
    reader: BufReader<UnixStream>,
    next: u64,
}

impl Client {
    pub fn connect(socket: &Path, timeout: Duration) -> Result<Self, ClientError> {
        let stream = UnixStream::connect(socket).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => {
                ClientError::NotRunning(socket.to_owned())
            }
            _ => ClientError::Io(e),
        })?;
        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;
        Ok(Self {
            reader: BufReader::new(stream.try_clone()?),
            writer: stream,
            next: 1,
        })
    }

    pub fn unbounded(self) -> Result<Self, ClientError> {
        self.reader.get_ref().set_read_timeout(None)?;
        self.writer.set_write_timeout(None)?;
        Ok(self)
    }

    pub fn closer(&self) -> Result<UnixStream, ClientError> {
        Ok(self.writer.try_clone()?)
    }

    pub fn call_secret(
        &mut self,
        method: &str,
        params: &Value,
    ) -> Result<Zeroizing<Vec<u8>>, ClientError> {
        let id = self.next;
        self.next += 1;
        self.writer
            .write_all(&proto::encode_request(id, method, params))?;
        let mut line = Zeroizing::new(Vec::with_capacity(SECRET_REPLY));
        (&mut self.reader)
            .take(SECRET_REPLY as u64)
            .read_until(b'\n', &mut line)?;
        if line.last() != Some(&b'\n') {
            return Err(ClientError::Protocol(
                "the reply is cut or too long for a secret".into(),
            ));
        }
        let head: Head = serde_json::from_slice(&line)
            .map_err(|_| ClientError::Protocol("the reply is not a response".into()))?;
        if head.error.is_some() {
            let reply = proto::parse_response(&line).map_err(ClientError::Protocol)?;
            return match reply.outcome {
                Err(e) => Err(ClientError::Rpc(e)),
                Ok(_) => Err(ClientError::Protocol("a result and an error".into())),
            };
        }
        if head.id != id {
            return Err(ClientError::Protocol("the reply answers another id".into()));
        }
        Ok(line)
    }

    pub fn call_streaming(
        mut self,
        method: &str,
        params: &Value,
    ) -> Result<(Value, BufReader<UnixStream>, UnixStream), ClientError> {
        let result = self.call(method, params)?;
        self.reader.get_ref().set_read_timeout(None)?;
        self.writer.set_write_timeout(None)?;
        Ok((result, self.reader, self.writer))
    }

    pub fn call(&mut self, method: &str, params: &Value) -> Result<Value, ClientError> {
        let id = self.next;
        self.next += 1;
        self.writer
            .write_all(&proto::encode_request(id, method, params))?;
        let mut line = Vec::new();
        (&mut self.reader)
            .take(MAX_REPLY)
            .read_until(b'\n', &mut line)?;
        if line.last() != Some(&b'\n') {
            return Err(ClientError::Protocol(
                "the connection closed mid-reply".into(),
            ));
        }
        let reply = proto::parse_response(&line).map_err(ClientError::Protocol)?;
        match (reply.id == id || reply.id.is_null(), reply.outcome) {
            (false, _) => Err(ClientError::Protocol("the reply answers another id".into())),
            (true, Err(e)) => Err(ClientError::Rpc(e)),
            (true, Ok(_)) if reply.id.is_null() => {
                Err(ClientError::Protocol("a result without an id".into()))
            }
            (true, Ok(result)) => Ok(result),
        }
    }
}
