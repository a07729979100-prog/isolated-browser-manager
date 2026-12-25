use std::net::SocketAddr;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::timeout;

use crate::error::{CoreError, CoreResult};
use crate::models::{LocalProxyEndpoint, ProxyConfig, ProxyProtocol};

const MAX_HTTP_HEADER_BYTES: usize = 64 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Local loopback proxy forwarder bound on `127.0.0.1:<ephemeral_port>`.
/// Handles HTTP `Proxy-Authorization` header injection and SOCKS5 username/password
/// authentication transparently so the browser does not show credential prompts.
pub struct ProxyForwarder {
    local_addr: SocketAddr,
    protocol: ProxyProtocol,
    shutdown_tx: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
}

impl ProxyForwarder {
    pub fn port(&self) -> u16 {
        self.local_addr.port()
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn local_endpoint(&self) -> LocalProxyEndpoint {
        LocalProxyEndpoint {
            protocol: match self.protocol {
                ProxyProtocol::Socks5 => ProxyProtocol::Socks5,
                ProxyProtocol::Http | ProxyProtocol::Https => ProxyProtocol::Http,
            },
            host: "127.0.0.1".into(),
            port: self.port(),
        }
    }

    /// Signals the accept loop to stop and waits briefly for it to exit.
    pub async fn stop(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(task) = self.task.take() {
            let _ = timeout(Duration::from_secs(2), task).await;
        }
    }
}

impl Drop for ProxyForwarder {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

/// Starts a loopback forwarder on `127.0.0.1:0` routing traffic to `upstream`.
pub async fn start_proxy_forwarder(upstream: ProxyConfig) -> CoreResult<ProxyForwarder> {
    if upstream.host.trim().is_empty() {
        return Err(CoreError::InvalidProxy("proxy host cannot be empty".into()));
    }
    if upstream.port == 0 {
        return Err(CoreError::InvalidProxy("proxy port must be 1..=65535".into()));
    }

    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|e| CoreError::ProxyForwarder(format!("failed to bind loopback socket: {e}")))?;
    let local_addr = listener.local_addr()?;
    let protocol = upstream.protocol;

    let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();

    let task = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut shutdown_rx => {
                    break;
                }
                accept_res = listener.accept() => {
                    let Ok((client, _peer)) = accept_res else {
                        break;
                    };
                    let upstream_cfg = upstream.clone();
                    tokio::spawn(async move {
                        let res = match upstream_cfg.protocol {
                            ProxyProtocol::Http | ProxyProtocol::Https => {
                                handle_http_client(client, &upstream_cfg).await
                            }
                            ProxyProtocol::Socks5 => {
                                handle_socks5_client(client, &upstream_cfg).await
                            }
                        };
                        let _ = res;
                    });
                }
            }
        }
    });

    Ok(ProxyForwarder {
        local_addr,
        protocol,
        shutdown_tx: Some(shutdown_tx),
        task: Some(task),
    })
}

async fn connect_upstream(cfg: &ProxyConfig) -> CoreResult<TcpStream> {
    let addr = format!("{}:{}", cfg.host.trim(), cfg.port);
    let stream = timeout(CONNECT_TIMEOUT, TcpStream::connect(&addr))
        .await
        .map_err(|_| CoreError::ProxyForwarder(format!("connect timeout to {addr}")))?
        .map_err(|e| CoreError::ProxyForwarder(format!("connect failed to {addr}: {e}")))?;
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

async fn handle_http_client(mut client: TcpStream, upstream_cfg: &ProxyConfig) -> CoreResult<()> {
    let mut header_buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 2048];
    let header_end = loop {
        let n = client.read(&mut chunk).await?;
        if n == 0 {
            return Ok(());
        }
        header_buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = find_header_end(&header_buf) {
            break pos;
        }
        if header_buf.len() > MAX_HTTP_HEADER_BYTES {
            return Err(CoreError::ProxyForwarder(
                "HTTP proxy request header exceeded limit".into(),
            ));
        }
    };

    let head = &header_buf[..header_end];
    let rest = &header_buf[header_end..];

    let outgoing_head = match build_basic_auth_header(upstream_cfg) {
        Some(auth_hdr) => inject_proxy_auth_header(head, &auth_hdr),
        None => head.to_vec(),
    };

    let mut upstream = connect_upstream(upstream_cfg).await?;
    upstream.write_all(&outgoing_head).await?;
    if !rest.is_empty() {
        upstream.write_all(rest).await?;
    }
    upstream.flush().await?;

    let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await?;
    Ok(())
}

async fn handle_socks5_client(mut client: TcpStream, upstream_cfg: &ProxyConfig) -> CoreResult<()> {
    // 1. Client greeting: VER (0x05), NMETHODS, METHODS...
    let mut greeting = [0u8; 2];
    client.read_exact(&mut greeting).await?;
    if greeting[0] != 0x05 {
        return Err(CoreError::ProxyForwarder("client is not SOCKS5".into()));
    }
    let mut methods = vec![0u8; greeting[1] as usize];
    client.read_exact(&mut methods).await?;
    // Local loopback listener accepts no-auth (0x00)
    client.write_all(&[0x05, 0x00]).await?;
    client.flush().await?;

    // 2. Read client request header: VER, CMD, RSV, ATYP
    let mut req_head = [0u8; 4];
    client.read_exact(&mut req_head).await?;
    if req_head[0] != 0x05 {
        return Err(CoreError::ProxyForwarder("invalid SOCKS5 request version".into()));
    }
    let req_rest = read_socks5_addr_and_port(&mut client, req_head[3]).await?;

    // 3. Connect and authenticate to upstream SOCKS5 server
    let mut upstream = connect_upstream(upstream_cfg).await?;
    let has_auth = upstream_cfg
        .username
        .as_deref()
        .map(|u| !u.is_empty())
        .unwrap_or(false);

    if has_auth {
        upstream.write_all(&[0x05, 0x02, 0x00, 0x02]).await?;
    } else {
        upstream.write_all(&[0x05, 0x01, 0x00]).await?;
    }
    upstream.flush().await?;

    let mut chosen = [0u8; 2];
    upstream.read_exact(&mut chosen).await?;
    if chosen[0] != 0x05 {
        return Err(CoreError::ProxyForwarder("upstream is not SOCKS5".into()));
    }

    match chosen[1] {
        0x00 => {}
        0x02 => {
            let user = upstream_cfg.username.as_deref().unwrap_or("");
            let pass = upstream_cfg.password.as_deref().unwrap_or("");
            if user.len() > 255 || pass.len() > 255 {
                return Err(CoreError::InvalidProxy(
                    "SOCKS5 username/password exceeds 255 bytes".into(),
                ));
            }
            let mut auth_msg = Vec::with_capacity(3 + user.len() + pass.len());
            auth_msg.push(0x01); // RFC 1929 subnegotiation version
            auth_msg.push(user.len() as u8);
            auth_msg.extend_from_slice(user.as_bytes());
            auth_msg.push(pass.len() as u8);
            auth_msg.extend_from_slice(pass.as_bytes());
            upstream.write_all(&auth_msg).await?;
            upstream.flush().await?;

            let mut auth_reply = [0u8; 2];
            upstream.read_exact(&mut auth_reply).await?;
            if auth_reply[1] != 0x00 {
                let _ = client.write_all(&[0x05, 0x01, 0x00, 0x01, 0, 0, 0, 0, 0, 0]).await;
                return Err(CoreError::ProxyForwarder("SOCKS5 upstream auth rejected".into()));
            }
        }
        _ => {
            return Err(CoreError::ProxyForwarder(
                "upstream SOCKS5 server rejected authentication methods".into(),
            ));
        }
    }

    // 4. Forward client request verbatim (preserves ATYP=0x03 domain for remote DNS)
    upstream.write_all(&req_head).await?;
    upstream.write_all(&req_rest).await?;
    upstream.flush().await?;

    // 5. Relay upstream reply back to client
    let mut reply_head = [0u8; 4];
    upstream.read_exact(&mut reply_head).await?;
    let reply_rest = read_socks5_addr_and_port(&mut upstream, reply_head[3]).await?;
    client.write_all(&reply_head).await?;
    client.write_all(&reply_rest).await?;
    client.flush().await?;

    if reply_head[1] != 0x00 {
        return Ok(());
    }

    let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await?;
    Ok(())
}

async fn read_socks5_addr_and_port(stream: &mut TcpStream, atyp: u8) -> CoreResult<Vec<u8>> {
    match atyp {
        0x01 => {
            let mut buf = vec![0u8; 4 + 2];
            stream.read_exact(&mut buf).await?;
            Ok(buf)
        }
        0x03 => {
            let mut len_buf = [0u8; 1];
            stream.read_exact(&mut len_buf).await?;
            let mut buf = Vec::with_capacity(1 + len_buf[0] as usize + 2);
            buf.push(len_buf[0]);
            let mut rest = vec![0u8; len_buf[0] as usize + 2];
            stream.read_exact(&mut rest).await?;
            buf.extend_from_slice(&rest);
            Ok(buf)
        }
        0x04 => {
            let mut buf = vec![0u8; 16 + 2];
            stream.read_exact(&mut buf).await?;
            Ok(buf)
        }
        _ => Err(CoreError::ProxyForwarder(format!(
            "unsupported SOCKS5 ATYP: {atyp}"
        ))),
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|pos| pos + 4)
}

fn build_basic_auth_header(cfg: &ProxyConfig) -> Option<String> {
    let user = cfg.username.as_deref()?;
    if user.is_empty() {
        return None;
    }
    let pass = cfg.password.as_deref().unwrap_or("");
    let raw = format!("{user}:{pass}");
    let encoded = base64_encode(raw.as_bytes());
    Some(format!("Proxy-Authorization: Basic {encoded}\r\n"))
}

/// Inserts `auth_header` before the terminating `\r\n\r\n` if no `Proxy-Authorization`
/// header is already present.
pub(crate) fn inject_proxy_auth_header(raw_head: &[u8], auth_header: &str) -> Vec<u8> {
    let lower = String::from_utf8_lossy(raw_head).to_ascii_lowercase();
    if lower.contains("\r\nproxy-authorization:") {
        return raw_head.to_vec();
    }
    if raw_head.ends_with(b"\r\n\r\n") {
        let insert_at = raw_head.len() - 2;
        let mut out = Vec::with_capacity(raw_head.len() + auth_header.len());
        out.extend_from_slice(&raw_head[..insert_at]);
        out.extend_from_slice(auth_header.as_bytes());
        out.extend_from_slice(&raw_head[insert_at..]);
        out
    } else {
        raw_head.to_vec()
    }
}

/// Minimal RFC 4648 standard Base64 encoder (avoids extra crate dependency).
pub(crate) fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(((input.len() + 2) / 3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;

        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_base64_rfc4648() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"qa_user:qa_pass"), "cWFfdXNlcjpxYV9wYXNz");
    }

    #[test]
    fn injects_proxy_authorization_before_header_end() {
        let req = b"CONNECT example.com:443 HTTP/1.1\r\nHost: example.com:443\r\n\r\n";
        let injected = inject_proxy_auth_header(req, "Proxy-Authorization: Basic dXNlcjpwYXNz\r\n");
        let text = String::from_utf8(injected).unwrap();
        assert!(text.contains("Proxy-Authorization: Basic dXNlcjpwYXNz\r\n\r\n"));
        assert!(text.starts_with("CONNECT example.com:443 HTTP/1.1\r\n"));
    }

    #[test]
    fn skips_duplicate_proxy_authorization() {
        let req = b"GET http://example.com/ HTTP/1.1\r\nProxy-Authorization: Basic AAA\r\n\r\n";
        let out = inject_proxy_auth_header(req, "Proxy-Authorization: Basic BBB\r\n");
        assert_eq!(out, req);
    }

    #[tokio::test]
    async fn forwards_http_request_with_injected_auth() {
        // Fake upstream HTTP proxy asserting Proxy-Authorization is injected
        let mock_listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let mock_port = mock_listener.local_addr().unwrap().port();

        let server = tokio::spawn(async move {
            let (mut sock, _) = mock_listener.accept().await.unwrap();
            let mut buf = [0u8; 1024];
            let n = sock.read(&mut buf).await.unwrap();
            let received = String::from_utf8_lossy(&buf[..n]).to_string();
            sock.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .unwrap();
            received
        });

        let upstream_cfg = ProxyConfig {
            protocol: ProxyProtocol::Http,
            host: "127.0.0.1".into(),
            port: mock_port,
            username: Some("qa".into()),
            password: Some("secret".into()),
        };

        let fwd = start_proxy_forwarder(upstream_cfg).await.unwrap();
        let mut client = TcpStream::connect(fwd.local_addr()).await.unwrap();
        client
            .write_all(b"CONNECT example.com:443 HTTP/1.1\r\nHost: example.com:443\r\n\r\n")
            .await
            .unwrap();
        let mut resp = [0u8; 128];
        let n = client.read(&mut resp).await.unwrap();
        let resp_str = String::from_utf8_lossy(&resp[..n]);
        assert!(resp_str.contains("200 Connection Established"));

        let received = server.await.unwrap();
        assert!(received.contains("Proxy-Authorization: Basic cWE6c2VjcmV0"));
        fwd.stop().await;
    }
}
