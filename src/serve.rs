//! A local HTTP/1.1 host. One bounded request per connection, a bounded
//! queue and a fixed number of workers. The program cannot open a listener.
use panda_lang::{HttpResponse, HttpService};
use std::{
    io::{self, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Mutex,
        mpsc::{TrySendError, sync_channel},
    },
    thread,
    time::{Duration, Instant},
};

const HEADER: usize = 16 * 1024;
const BODY: usize = 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(5);

struct Request {
    method: String,
    target: String,
    body: String,
}

fn read_more(
    stream: &mut TcpStream,
    deadline: Instant,
    data: &mut Vec<u8>,
    max: usize,
) -> Result<(), u16> {
    let remaining = deadline
        .checked_duration_since(Instant::now())
        .ok_or(408u16)?;
    stream
        .set_read_timeout(Some(remaining))
        .map_err(|_| 408u16)?;
    let mut bytes = [0; 8192];
    let len = max.min(bytes.len());
    match stream.read(&mut bytes[..len]) {
        Ok(0) => Err(400),
        Ok(n) => {
            data.extend_from_slice(&bytes[..n]);
            Ok(())
        }
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
            ) =>
        {
            Err(408)
        }
        Err(_) => Err(400),
    }
}

fn request(stream: &mut TcpStream) -> Result<Request, u16> {
    let deadline = Instant::now() + TIMEOUT;
    let mut data = vec![];
    let header_end = loop {
        if data.len() >= HEADER {
            return Err(431);
        }
        let start = data.len().saturating_sub(3);
        let remaining = HEADER - data.len();
        read_more(stream, deadline, &mut data, remaining)?;
        if let Some(i) = data[start..].windows(4).position(|w| w == b"\r\n\r\n") {
            break start + i + 4;
        }
    };
    if data[..header_end]
        .split(|&b| b == b'\n')
        .any(|s| !s.is_empty() && !s.ends_with(b"\r"))
    {
        return Err(400);
    }
    let mut headers = [httparse::EMPTY_HEADER; 64];
    let mut parsed = httparse::Request::new(&mut headers);
    if parsed.parse(&data[..header_end]) != Ok(httparse::Status::Complete(header_end))
        || parsed.version != Some(1)
    {
        return Err(400);
    }
    let method = parsed.method.ok_or(400u16)?.to_owned();
    let target = parsed.path.ok_or(400u16)?.to_owned();
    if !matches!(
        method.as_str(),
        "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE" | "OPTIONS"
    ) {
        return Err(405);
    }
    if !target.starts_with('/')
        || target.len() > 8192
        || target.contains('#')
        || !target.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(400);
    }
    let mut length = None;
    let mut host = false;
    for h in parsed.headers {
        if h.name.eq_ignore_ascii_case("host") {
            if host || h.value.is_empty() || !h.value.iter().all(u8::is_ascii_graphic) {
                return Err(400);
            }
            host = true;
        } else if h.name.eq_ignore_ascii_case("content-length") {
            if length.is_some() || h.value.is_empty() || !h.value.iter().all(u8::is_ascii_digit) {
                return Err(400);
            }
            let n = std::str::from_utf8(h.value)
                .map_err(|_| 400u16)?
                .parse::<usize>()
                .map_err(|_| 413u16)?;
            if n > BODY {
                return Err(413);
            }
            length = Some(n);
        } else if h.name.eq_ignore_ascii_case("transfer-encoding")
            || h.name.eq_ignore_ascii_case("upgrade")
        {
            return Err(400);
        } else if h.name.eq_ignore_ascii_case("expect") {
            return Err(417);
        }
    }
    if !host {
        return Err(400);
    }
    let end = header_end + length.unwrap_or_default();
    if data.len() > end {
        return Err(400);
    }
    while data.len() < end {
        let remaining = end - data.len();
        read_more(stream, deadline, &mut data, remaining)?;
    }
    let body = String::from_utf8(data.split_off(header_end)).map_err(|_| 400u16)?;
    Ok(Request {
        method,
        target,
        body,
    })
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        413 => "Content Too Large",
        417 => "Expectation Failed",
        422 => "Unprocessable Content",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Response",
    }
}

fn respond(
    mut stream: TcpStream,
    response: Result<HttpResponse, u16>,
    head: bool,
) -> io::Result<()> {
    stream.set_write_timeout(Some(TIMEOUT))?;
    let response = response.unwrap_or_else(|status| HttpResponse {
        status,
        body: reason(status).into(),
        content_type: "text/plain",
    });
    let code = response.status;
    let length = if matches!(code, 204 | 304) {
        String::new()
    } else {
        format!("Content-Length: {}\r\n", response.body.len())
    };
    let header = format!(
        "HTTP/1.1 {code} {}\r\nContent-Type: {}; charset=utf-8\r\n{length}Connection: close\r\nX-Content-Type-Options: nosniff\r\n\r\n",
        reason(code),
        response.content_type
    );
    stream.write_all(header.as_bytes())?;
    if !head {
        stream.write_all(response.body.as_bytes())?;
    }
    stream.flush()
}

fn handle(mut stream: TcpStream, service: &HttpService) {
    let mut head = false;
    let response = request(&mut stream).and_then(|req| {
        head = req.method == "HEAD";
        service
            .handle(&req.method, &req.target, req.body)
            .map_err(|_| 500)
    });
    let _ = respond(stream, response, head);
}

pub fn listen(
    service: HttpService,
    address: SocketAddr,
    workers: usize,
    limit: Option<usize>,
) -> io::Result<()> {
    let listener = TcpListener::bind(address)?;
    let (send, receive) = sync_channel::<TcpStream>(workers * 2);
    let receive = Mutex::new(receive);
    thread::scope(|scope| {
        // Move the sender into this scope. Every error path must disconnect it
        // before the worker join, including failures to start the next thread.
        let queue = send;
        for i in 0..workers {
            thread::Builder::new()
                .name(format!("panda-http-{i}"))
                .spawn_scoped(scope, || {
                    loop {
                        let stream = receive.lock().unwrap().recv();
                        let Ok(stream) = stream else {
                            return;
                        };
                        handle(stream, &service);
                    }
                })?;
        }
        writeln!(
            io::stdout(),
            "Listening on http://{}",
            listener.local_addr()?
        )?;
        io::stdout().flush()?;
        for stream in listener.incoming().take(limit.unwrap_or(usize::MAX)) {
            match queue.try_send(stream?) {
                Ok(()) => {}
                Err(TrySendError::Full(stream)) => {
                    let _ = respond(stream, Err(503), false);
                }
                Err(TrySendError::Disconnected(_)) => {
                    return Err(io::Error::other("no HTTP workers available"));
                }
            }
        }
        Ok(())
    })
}
